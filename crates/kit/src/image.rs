//! JPEG decoding and an LRU image cache backed by a small worker pool.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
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
    pub px: Pixels,
    pub opaque: bool,
}

impl Image {
    pub fn bytes(&self) -> usize {
        self.px.len() * 4
    }
}

/// The pixels of an [`Image`], read as a `[u32]`: owned memory, or (Linux) a read-only mapping of
/// a thumbnail file, whose pages the kernel shares with the page cache and can drop at any time.
pub struct Pixels(Store);

enum Store {
    Owned(Vec<u32>),
    #[cfg(target_os = "linux")]
    Mapped(mapped::Mapping),
}

impl std::ops::Deref for Pixels {
    type Target = [u32];
    fn deref(&self) -> &[u32] {
        match &self.0 {
            Store::Owned(v) => v,
            #[cfg(target_os = "linux")]
            Store::Mapped(m) => m.pixels(),
        }
    }
}

impl From<Vec<u32>> for Pixels {
    fn from(v: Vec<u32>) -> Pixels {
        Pixels(Store::Owned(v))
    }
}

#[cfg(target_os = "linux")]
mod mapped {
    use std::os::fd::AsRawFd;
    use std::sync::Mutex;

    /// Address and length of every live mapping, for [`release`].
    static LIVE: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

    /// A read-only mapping of a whole thumbnail file: `header` bytes, then the pixels.
    pub struct Mapping {
        base: *const u8,
        len: usize,
        header: usize,
    }

    // SAFETY: the mapping is never written to and is unmapped only by `drop`.
    unsafe impl Send for Mapping {}
    unsafe impl Sync for Mapping {}

    impl Mapping {
        /// Maps the first `len` bytes of `file`, which must be at least that long. `header` is a
        /// multiple of 4 no larger than `len`.
        pub fn new(file: &std::fs::File, header: usize, len: usize) -> Option<Mapping> {
            // SAFETY: a new private read-only mapping at an address the kernel picks.
            let base = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE | libc::MAP_POPULATE, file.as_raw_fd(), 0) };
            if base == libc::MAP_FAILED {
                return None;
            }
            LIVE.lock().unwrap().push((base as usize, len));
            Some(Mapping { base: base as *const u8, len, header })
        }

        pub fn pixels(&self) -> &[u32] {
            // SAFETY: the range lies inside the mapping, and is aligned (the mapping starts on a
            // page boundary and `header` is a multiple of 4). The file cannot shrink under the
            // mapping, which would fault: thumbnails are never rewritten in place, only replaced
            // by rename or removed by unlink, and both leave the mapped file as it was.
            unsafe { std::slice::from_raw_parts(self.base.add(self.header).cast(), (self.len - self.header) / 4) }
        }
    }

    impl Drop for Mapping {
        fn drop(&mut self) {
            let mut live = LIVE.lock().unwrap();
            if let Some(i) = live.iter().position(|&(base, _)| base == self.base as usize) {
                live.swap_remove(i);
            }
            // SAFETY: mapped by `new`, and no slice of it outlives `self`.
            unsafe { libc::munmap(self.base as *mut libc::c_void, self.len) };
        }
    }

    /// Drops the page-table entries of every mapping, so their pages stop counting against this
    /// process. They come back from the page cache at the next read.
    pub fn release() {
        // Held during the calls, so no mapping is unmapped meanwhile.
        for &(base, len) in LIVE.lock().unwrap().iter() {
            // SAFETY: a live, read-only file mapping: its contents are the file's.
            unsafe { libc::madvise(base as *mut libc::c_void, len, libc::MADV_DONTNEED) };
        }
    }
}

/// Takes the mapped thumbnails out of this process's resident memory (when the app goes idle).
pub(crate) fn release_mapped() {
    #[cfg(target_os = "linux")]
    mapped::release();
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
    Some(pack_rgb(&rgb, w, h))
}

fn pack_rgb(rgb: &[u8], w: u32, h: u32) -> Image {
    let px = rgb[..w as usize * h as usize * 3]
        .chunks_exact(3)
        .map(|c| 0xFF00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32)
        .collect::<Vec<u32>>();
    Image { w, h, px: px.into(), opaque: true }
}

/// Decodes a JPEG and area-averages it (cover crop) straight to `w` x `h`; the full-size
/// buffer is freed before returning.
pub fn decode_jpeg_cover(data: &[u8], w: u32, h: u32) -> Option<Image> {
    let (rgb, sw, sh) = decode_rgb(data)?;
    Some(resize_cover_rgb(&rgb, sw, sh, w, h))
}

/// Area-average cover-crop resize of tightly packed RGB bytes.
pub fn resize_cover_rgb(rgb: &[u8], sw: u32, sh: u32, w: u32, h: u32) -> Image {
    if sw == w && sh == h && w > 0 && h > 0 {
        return pack_rgb(rgb, w, h);
    }
    let (sw, sh, w, h) = (sw as usize, sh as usize, w.max(1) as usize, h.max(1) as usize);
    let f = (sw as f32 / w as f32).min(sh as f32 / h as f32);
    let ox = (sw as f32 - w as f32 * f) / 2.0;
    let oy = (sh as f32 - h as f32 * f) / 2.0;
    // Every output row samples the same horizontal spans.
    let columns: Vec<_> = (0..w).map(|i| {
        let x0 = ((ox + i as f32 * f).floor() as usize).min(sw - 1);
        let x1 = ((ox + (i + 1) as f32 * f).ceil() as usize).clamp(x0 + 1, sw);
        (x0, x1)
    }).collect();
    let mut px = Vec::with_capacity(w * h);
    for j in 0..h {
        let y0 = ((oy + j as f32 * f).floor() as usize).min(sh - 1);
        let y1 = ((oy + (j + 1) as f32 * f).ceil() as usize).clamp(y0 + 1, sh);
        for &(x0, x1) in &columns {
            let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
            for yy in y0..y1 {
                for p in rgb[(yy * sw + x0) * 3..(yy * sw + x1) * 3].chunks_exact(3) {
                    r += p[0] as u32;
                    g += p[1] as u32;
                    b += p[2] as u32;
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            px.push(0xFF00_0000 | (r / n) << 16 | (g / n) << 8 | (b / n));
        }
    }
    Image { w: w as u32, h: h as u32, px: px.into(), opaque: true }
}

/// Where a cached image comes from.
pub enum Source {
    File(PathBuf),
    Bytes(Vec<u8>),
    /// A JPEG file whose decoded and resized pixels are kept next to it as a raw thumbnail
    /// (`thumbs/<stem>.<w>x<h>.argb`): the first decode writes it, later ones map it (Linux) or
    /// read it back with no JPEG decode and no resize, and get exactly the same pixels. The file
    /// itself is never touched, other users of it (palette, a larger view) keep reading the
    /// original.
    Thumbed(PathBuf),
}

// A thumbnail is a header and then the pixels as `Image` holds them, `0xFFRRGGBB` words in little
// endian order (the only byte order the app targets).
const THUMB_MAGIC: &[u8; 4] = b"TNT2";
/// A multiple of 4, so the pixels of a mapped file are aligned.
const THUMB_HEADER: usize = 64;
/// Most bytes one `thumbs` folder keeps; the oldest thumbnails are dropped beyond it.
const THUMB_DIR_BUDGET: u64 = 86 << 20;

/// `<dir>/thumbs/<stem>.<w>x<h>.argb` for the image file `file`.
fn thumb_path(file: &Path, w: u32, h: u32) -> Option<PathBuf> {
    let stem = file.file_stem()?.to_str()?;
    Some(file.parent()?.join("thumbs").join(format!("{stem}.{w}x{h}.argb")))
}

/// Length and modification time of `file`: a thumbnail is only valid for the file it came from.
fn file_stamp(file: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(file).ok()?;
    let ns = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    Some((meta.len(), ns as u64))
}

/// Opens a thumbnail: `None` when it is missing, damaged, for another size, or for another version
/// of the image file.
fn read_thumb(thumb: &Path, w: u32, h: u32, stamp: (u64, u64)) -> Option<Image> {
    use std::io::Read;
    let mut f = std::fs::File::open(thumb).ok()?;
    let n = w as usize * h as usize;
    if f.metadata().ok()?.len() != (THUMB_HEADER + n * 4) as u64 {
        return None;
    }
    let mut head = [0u8; THUMB_HEADER];
    f.read_exact(&mut head).ok()?;
    let word = |i: usize| u32::from_le_bytes(head[i..i + 4].try_into().unwrap());
    let quad = |i: usize| u64::from_le_bytes(head[i..i + 8].try_into().unwrap());
    if &head[..4] != THUMB_MAGIC || word(4) != w || word(8) != h || quad(12) != stamp.0 || quad(20) != stamp.1 {
        return None;
    }
    #[cfg(target_os = "linux")]
    if let Some(m) = mapped::Mapping::new(&f, THUMB_HEADER, THUMB_HEADER + n * 4) {
        return Some(Image { w, h, px: Pixels(Store::Mapped(m)), opaque: true });
    }
    // Read where files cannot be mapped. Windows would refuse to replace or delete a mapped one.
    let mut px = vec![0u32; n];
    // SAFETY: the bytes of `px`, exactly; any bytes are valid `u32`s.
    let bytes = unsafe { std::slice::from_raw_parts_mut(px.as_mut_ptr().cast::<u8>(), n * 4) };
    f.read_exact(bytes).ok()?;
    Some(Image { w, h, px: px.into(), opaque: true })
}

/// Writes the thumbnail of `img` (opaque pixels) and drops the thumbnails of other sizes of the
/// same image and those whose image file is gone. Best effort: a failure only means the next
/// launch decodes the JPEG again.
fn write_thumb(file: &Path, thumb: &Path, img: &Image, stamp: (u64, u64)) {
    use std::io::Write;
    let Some(dir) = thumb.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    // One per process: two writing into the same file could leave it mixed.
    let tmp = thumb.with_extension(format!("{}.tmp", std::process::id()));
    let write = || -> std::io::Result<()> {
        let mut out = std::fs::File::create(&tmp)?;
        let mut head = [0u8; THUMB_HEADER];
        head[..4].copy_from_slice(THUMB_MAGIC);
        head[4..8].copy_from_slice(&img.w.to_le_bytes());
        head[8..12].copy_from_slice(&img.h.to_le_bytes());
        head[12..20].copy_from_slice(&stamp.0.to_le_bytes());
        head[20..28].copy_from_slice(&stamp.1.to_le_bytes());
        out.write_all(&head)?;
        // SAFETY: the bytes of the pixels, exactly.
        out.write_all(unsafe { std::slice::from_raw_parts(img.px.as_ptr().cast::<u8>(), img.px.len() * 4) })?;
        out.flush()
    };
    if write().and_then(|()| std::fs::rename(&tmp, thumb)).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    let (Some(keep), Some(parent), Some(stem)) = (thumb.file_name(), file.parent(), file.file_stem().and_then(|s| s.to_str())) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut kept = Vec::new();
    let mut total = 0;
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(of) = name.to_str().and_then(|n| n.split('.').next()) else { continue };
        let orphan = !parent.join(format!("{of}.jpg")).exists();
        if name != keep && (of == stem || orphan) {
            let _ = std::fs::remove_file(e.path());
        } else if let Ok(meta) = e.metadata() {
            total += meta.len();
            kept.push((meta.modified().ok(), meta.len(), e.path(), name == keep));
        }
    }
    // Over budget: the oldest thumbnails go (they are made again on demand).
    if total <= THUMB_DIR_BUDGET {
        return;
    }
    kept.sort_by_key(|k| k.0);
    for (_, len, path, is_new) in kept {
        if total <= THUMB_DIR_BUDGET {
            break;
        }
        if !is_new && std::fs::remove_file(path).is_ok() {
            total -= len;
        }
    }
}

/// Image file, thumbnail path and the stamp of the file, for [`write_thumb`].
type ThumbToWrite = (PathBuf, PathBuf, (u64, u64));

/// One decode job: the image (None when it cannot be decoded) and, for a [`Source::Thumbed`]
/// that had no valid thumbnail, what is needed to write it afterwards.
fn load(src: Source, w: u32, h: u32) -> (Option<Arc<Image>>, Option<ThumbToWrite>) {
    let decode = |d: &[u8]| decode_jpeg_cover(d, w, h).map(Arc::new);
    let result = match src {
        Source::Bytes(b) => (decode(&b), None),
        Source::File(p) => (std::fs::read(p).ok().and_then(|d| decode(&d)), None),
        Source::Thumbed(p) => {
            let cache = thumb_path(&p, w, h).zip(file_stamp(&p));
            if let Some((thumb, stamp)) = &cache
                && let Some(img) = read_thumb(thumb, w, h, *stamp)
            {
                return (Some(Arc::new(img)), None);
            }
            let img = std::fs::read(&p).ok().and_then(|d| decode(&d));
            let pending = cache.filter(|_| img.is_some()).map(|(thumb, stamp)| (p, thumb, stamp));
            (img, pending)
        }
    };
    // Only JPEG decodes leave large temporary buffers behind. A thumbnail
    // hit goes straight into its final allocation and skips the heap walk.
    trim_heap();
    result
}

/// Decode threads: a first screen of posters decodes in about half the time on two.
const WORKERS: usize = 2;

struct Job {
    key: u64,
    src: Source,
    w: u32,
    h: u32,
}

enum Outcome {
    Decoded(Option<Arc<Image>>),
    /// The same pixels as `old`, now backed by the thumbnail file just written.
    Remapped { old: Arc<Image>, new: Arc<Image> },
}

type Done = Arc<Mutex<Vec<(u64, Outcome)>>>;

struct Entry {
    img: Arc<Image>,
    tick: u64,
}

/// LRU image cache with a byte budget. Decoding happens on worker threads; when a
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

    /// Images held.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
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
        let _ = self.tx.as_ref().unwrap().send(Job { key, src, w, h });
    }

    fn spawn_worker(&self, rx: Arc<Mutex<Receiver<Job>>>) {
        let done = self.done.clone();
        let wake = self.wake.clone();
        let r = std::thread::Builder::new().name("kit-image".into()).stack_size(256 * 1024).spawn(move || {
            loop {
                let Ok(job) = rx.lock().unwrap().recv() else { break };
                let (img, thumb) = load(job.src, job.w, job.h);
                let send = |outcome| {
                    let notify = {
                        let mut queue = done.lock().unwrap();
                        queue.push((job.key, outcome));
                        queue.len() == 1
                    };
                    if notify {
                        wake();
                    }
                };
                // The picture goes out first; writing its thumbnail never delays it.
                send(Outcome::Decoded(img.clone()));
                if let (Some(old), Some((file, thumb, stamp))) = (img, thumb) {
                    write_thumb(&file, &thumb, &old, stamp);
                    // Swap the decoded pixels for the mapped file, as later launches have them.
                    if cfg!(target_os = "linux")
                        && let Some(new) = read_thumb(&thumb, job.w, job.h, stamp)
                    {
                        send(Outcome::Remapped { old, new: Arc::new(new) });
                    }
                }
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
        let mut keys = Vec::with_capacity(finished.len());
        for (key, outcome) in finished {
            let img = match outcome {
                Outcome::Decoded(img) => img,
                Outcome::Remapped { old, new } => {
                    // Unless the entry was dropped or decoded again meanwhile.
                    if let Some(e) = self.map.get_mut(&key)
                        && Arc::ptr_eq(&e.img, &old)
                    {
                        e.img = new;
                    }
                    continue;
                }
            };
            self.pending.remove(&key);
            match img {
                Some(img) => {
                    self.tick += 1;
                    self.bytes += img.bytes();
                    self.map.insert(key, Entry { img, tick: self.tick });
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

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tana-thumbs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn jpeg(w: u16, h: u16, seed: u8) -> Vec<u8> {
        let rgb: Vec<u8> = (0..w as usize * h as usize * 3).map(|i| (i as u8).wrapping_mul(7).wrapping_add(seed)).collect();
        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, 90).encode(&rgb, w, h, jpeg_encoder::ColorType::Rgb).unwrap();
        out
    }

    #[test]
    fn cover_packs_exact_sizes_and_averages_the_center_crop() {
        let rgb = [
            0, 0, 0, 10, 20, 30, 20, 30, 40, 255, 255, 255,
            0, 0, 0, 30, 40, 50, 40, 50, 60, 255, 255, 255,
        ];
        let full = resize_cover_rgb(&rgb, 4, 2, 4, 2);
        assert_eq!(full.px[1], 0xff0a141e);
        assert_eq!(full.px[7], 0xffffffff);
        assert_eq!(resize_cover_rgb(&rgb, 4, 2, 1, 1).px[..], [0xff19232d]);
    }

    #[test]
    fn a_thumbnail_gives_back_the_same_pixels_without_the_jpeg() {
        let dir = temp("same");
        let file = dir.join("7.jpg");
        std::fs::write(&file, jpeg(90, 135, 1)).unwrap();
        let (first, pending) = load(Source::Thumbed(file.clone()), 60, 90);
        let (file_, thumb, stamp) = pending.expect("first decode asks for a thumbnail");
        write_thumb(&file_, &thumb, first.as_ref().unwrap(), stamp);
        // the JPEG is not needed any more for the pixels (only its stamp)
        let (again, pending) = load(Source::Thumbed(file.clone()), 60, 90);
        assert!(pending.is_none());
        assert_eq!(first.unwrap().px[..], again.unwrap().px[..]);
        assert_eq!(std::fs::metadata(&thumb).unwrap().len(), (THUMB_HEADER + 60 * 90 * 4) as u64);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn another_size_or_another_file_version_decodes_again() {
        let dir = temp("stale");
        let file = dir.join("7.jpg");
        std::fs::write(&file, jpeg(90, 135, 1)).unwrap();
        let (img, pending) = load(Source::Thumbed(file.clone()), 60, 90);
        let (f, t, s) = pending.unwrap();
        write_thumb(&f, &t, img.as_ref().unwrap(), s);
        // a new size: the old thumbnail goes once the new one is written
        let (img2, pending) = load(Source::Thumbed(file.clone()), 30, 45);
        let (f, t2, s) = pending.expect("other size has no thumbnail");
        write_thumb(&f, &t2, img2.as_ref().unwrap(), s);
        assert!(!t.exists() && t2.exists());
        // the picture was replaced: the thumbnail no longer matches it
        std::fs::write(&file, jpeg(90, 135, 9)).unwrap();
        let (new, pending) = load(Source::Thumbed(file), 30, 45);
        assert!(pending.is_some());
        assert_ne!(new.unwrap().px[..], img2.unwrap().px[..]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_thumbnail_format_round_trips_and_rejects_what_does_not_match() {
        let dir = temp("format");
        let file = dir.join("7.jpg");
        let thumb = thumb_path(&file, 3, 2).unwrap();
        let px = vec![0xff000001, 0xff000002, 0xff000003, 0xff0a0b0c, 0xffffffff, 0xff102030];
        write_thumb(&file, &thumb, &Image { w: 3, h: 2, px: px.clone().into(), opaque: true }, (10, 20));
        let back = read_thumb(&thumb, 3, 2, (10, 20)).unwrap();
        assert_eq!((back.w, back.h, back.opaque), (3, 2, true));
        assert_eq!(back.px[..], px[..]);
        // released pages come back with the same contents, also once the file is gone
        std::fs::remove_file(&thumb).unwrap();
        release_mapped();
        assert_eq!(back.px[..], px[..]);

        write_thumb(&file, &thumb, &back, (10, 20));
        assert!(read_thumb(&thumb, 3, 2, (10, 21)).is_none(), "newer image file");
        assert!(read_thumb(&thumb, 3, 2, (11, 20)).is_none(), "other image file length");
        assert!(read_thumb(&thumb, 2, 3, (10, 20)).is_none(), "other shape");
        assert!(read_thumb(&thumb, 3, 3, (10, 20)).is_none(), "other size");
        let bytes = std::fs::read(&thumb).unwrap();
        std::fs::write(dir.join("short"), &bytes[..bytes.len() - 1]).unwrap();
        assert!(read_thumb(&dir.join("short"), 3, 2, (10, 20)).is_none(), "truncated");
        std::fs::write(dir.join("short"), &bytes[..THUMB_HEADER / 2]).unwrap();
        assert!(read_thumb(&dir.join("short"), 3, 2, (10, 20)).is_none(), "truncated header");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn thumbnails_of_vanished_pictures_are_dropped_and_garbage_is_ignored() {
        let dir = temp("orphan");
        std::fs::write(dir.join("1.jpg"), jpeg(30, 45, 1)).unwrap();
        std::fs::create_dir_all(dir.join("thumbs")).unwrap();
        std::fs::write(dir.join("thumbs/2.30x45.rgb"), b"old").unwrap();
        std::fs::write(dir.join("thumbs/1.30x45.rgb"), b"old format").unwrap();
        // a truncated thumbnail is not trusted
        let file = dir.join("1.jpg");
        let thumb = thumb_path(&file, 30, 45).unwrap();
        std::fs::write(&thumb, b"TNT2").unwrap();
        let (img, pending) = load(Source::Thumbed(file), 30, 45);
        let (f, t, s) = pending.unwrap();
        write_thumb(&f, &t, img.as_ref().unwrap(), s);
        assert!(!dir.join("thumbs/2.30x45.rgb").exists());
        assert!(!dir.join("thumbs/1.30x45.rgb").exists());
        assert!(thumb.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
