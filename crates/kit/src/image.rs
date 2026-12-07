//! JPEG decoding and an LRU image cache decoded on one small worker thread.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

/// Premultiplied ARGB pixels (`opaque` images have alpha 0xFF everywhere).
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u32>,
    pub opaque: bool,
}

impl Image {
    pub fn bytes(&self) -> usize {
        self.px.len() * 4
    }
}

/// Decodes a JPEG to RGB bytes (always 3 channels), freeing nothing else; returns (rgb, w, h).
fn decode_rgb(data: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let opts = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut dec = JpegDecoder::new_with_options(ZCursor::new(data), opts);
    let rgb = dec.decode().ok()?;
    let info = dec.info()?;
    let (w, h) = (info.width as u32, info.height as u32);
    if rgb.len() < (w as usize * h as usize * 3) {
        return None;
    }
    Some((rgb, w, h))
}

/// Decodes a JPEG at full size into an opaque image.
pub fn decode_jpeg(data: &[u8]) -> Option<Image> {
    let (rgb, w, h) = decode_rgb(data)?;
    let px = rgb[..w as usize * h as usize * 3]
        .chunks_exact(3)
        .map(|c| 0xFF00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32)
        .collect();
    Some(Image { w, h, px, opaque: true })
}

/// Decodes a JPEG and area-averages it (cover crop) straight to `w` x `h`; the full-size
/// buffer is freed before returning.
pub fn decode_jpeg_cover(data: &[u8], w: u32, h: u32) -> Option<Image> {
    let (rgb, sw, sh) = decode_rgb(data)?;
    Some(resize_cover_rgb(&rgb, sw, sh, w, h))
}

/// Area-average cover-crop resize of tightly packed RGB bytes.
pub fn resize_cover_rgb(rgb: &[u8], sw: u32, sh: u32, w: u32, h: u32) -> Image {
    let (sw, sh, w, h) = (sw as usize, sh as usize, w.max(1) as usize, h.max(1) as usize);
    let f = (sw as f32 / w as f32).min(sh as f32 / h as f32);
    let ox = (sw as f32 - w as f32 * f) / 2.0;
    let oy = (sh as f32 - h as f32 * f) / 2.0;
    let mut px = vec![0u32; w * h];
    for j in 0..h {
        let y0 = ((oy + j as f32 * f).floor() as usize).min(sh - 1);
        let y1 = ((oy + (j + 1) as f32 * f).ceil() as usize).clamp(y0 + 1, sh);
        for i in 0..w {
            let x0 = ((ox + i as f32 * f).floor() as usize).min(sw - 1);
            let x1 = ((ox + (i + 1) as f32 * f).ceil() as usize).clamp(x0 + 1, sw);
            let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
            for yy in y0..y1 {
                for p in rgb[(yy * sw + x0) * 3..(yy * sw + x1) * 3].chunks_exact(3) {
                    r += p[0] as u32;
                    g += p[1] as u32;
                    b += p[2] as u32;
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            px[j * w + i] = 0xFF00_0000 | (r / n) << 16 | (g / n) << 8 | (b / n);
        }
    }
    Image { w: w as u32, h: h as u32, px, opaque: true }
}

/// Where a cached image comes from.
pub enum Source {
    File(PathBuf),
    Bytes(Vec<u8>),
}

/// Decode threads: a first screen of posters decodes in about half the time on two.
const WORKERS: usize = 2;

struct Job {
    key: u64,
    src: Source,
    w: u32,
    h: u32,
}

type Done = Arc<Mutex<Vec<(u64, Option<Image>)>>>;

struct Entry {
    img: Arc<Image>,
    tick: u64,
}

/// LRU image cache with a byte budget. Decoding happens on a single worker thread; when a
/// result is ready the UI is woken through `wake` (see `Proxy::waker`) and must call `poll`.
pub struct ImageCache {
    map: HashMap<u64, Entry>,
    pending: HashSet<u64>,
    failed: HashSet<u64>,
    bytes: usize,
    budget: usize,
    tick: u64,
    tx: Option<Sender<Job>>,
    done: Done,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl ImageCache {
    pub fn new(budget_bytes: usize, wake: Arc<dyn Fn() + Send + Sync>) -> ImageCache {
        ImageCache {
            map: HashMap::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            bytes: 0,
            budget: budget_bytes,
            tick: 0,
            tx: None,
            done: Arc::new(Mutex::new(Vec::new())),
            wake,
        }
    }

    pub fn get(&mut self, key: u64) -> Option<Arc<Image>> {
        self.tick += 1;
        let t = self.tick;
        self.map.get_mut(&key).map(|e| {
            e.tick = t;
            e.img.clone()
        })
    }

    pub fn contains(&self, key: u64) -> bool {
        self.map.contains_key(&key)
    }

    pub fn is_pending(&self, key: u64) -> bool {
        self.pending.contains(&key)
    }

    /// True when `request` would do nothing: cached, pending or failed. Check it before building
    /// a `Source` (a path clone) on a hot path.
    pub fn knows(&self, key: u64) -> bool {
        self.map.contains_key(&key) || self.pending.contains(&key) || self.failed.contains(&key)
    }

    /// Queues a decode to `w` x `h` physical px (cover crop). No-op when cached, pending or failed.
    pub fn request(&mut self, key: u64, src: Source, w: u32, h: u32) {
        if self.map.contains_key(&key) || self.pending.contains(&key) || self.failed.contains(&key) {
            return;
        }
        if self.tx.is_none() {
            let (tx, rx) = channel::<Job>();
            self.tx = Some(tx);
            let rx = Arc::new(Mutex::new(rx));
            for _ in 0..WORKERS {
                self.spawn_worker(rx.clone());
            }
        }
        self.pending.insert(key);
        let _ =self.tx.as_ref().unwrap().send(Job { key, src, w, h });
    }

    fn spawn_worker(&self, rx: Arc<Mutex<Receiver<Job>>>) {
        let done = self.done.clone();
        let wake = self.wake.clone();
        let r = std::thread::Builder::new().name("kit-image".into()).stack_size(256 * 1024).spawn(move || {
            loop {
                let Ok(job) = rx.lock().unwrap().recv() else { break };
                let data = match job.src {
                    Source::File(p) => std::fs::read(p).ok(),
                    Source::Bytes(b) => Some(b),
                };
                let img = data.and_then(|d| {
                    let img = decode_jpeg_cover(&d, job.w, job.h);
                    drop(d);
                    img
                });
                trim_heap();
                done.lock().unwrap().push((job.key, img));
                wake();
            }
        });
        if r.is_err() {
            // Without a worker nothing can decode; requests stay pending forever, which is
            // harmless for a UI that simply keeps showing placeholders.
        }
    }

    /// Moves finished decodes into the cache; returns the keys that became available.
    pub fn poll(&mut self) -> Vec<u64> {
        let finished: Vec<_> = std::mem::take(&mut *self.done.lock().unwrap());
        let mut keys = Vec::new();
        for (key, img) in finished {
            self.pending.remove(&key);
            match img {
                Some(img) => {
                    self.tick += 1;
                    self.bytes += img.bytes();
                    self.map.insert(key, Entry { img: Arc::new(img), tick: self.tick });
                    keys.push(key);
                }
                None => {
                    self.failed.insert(key);
                }
            }
        }
        self.evict();
        keys
    }

    fn evict(&mut self) {
        while self.bytes > self.budget && self.map.len() > 1 {
            let Some((&k, _)) = self.map.iter().min_by_key(|(_, e)| e.tick) else { break };
            if let Some(e) = self.map.remove(&k) {
                self.bytes -= e.img.bytes();
            }
        }
    }

    pub fn remove(&mut self, key: u64) {
        if let Some(e) = self.map.remove(&key) {
            self.bytes -= e.img.bytes();
        }
        self.failed.remove(&key);
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.failed.clear();
        self.bytes = 0;
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Changes the byte budget (e.g. when the window or the card size changes). Takes effect at
    /// the next `poll`.
    pub fn set_budget(&mut self, bytes: usize) {
        self.budget = bytes;
    }

    /// Drops least recently used images until the budget holds (after `set_budget` shrank it).
    pub fn trim(&mut self) {
        self.evict();
    }
}

#[cfg(target_os = "linux")]
fn trim_heap() {
    unsafe {
        libc::malloc_trim(0);
    }
}
#[cfg(not(target_os = "linux"))]
fn trim_heap() {}
