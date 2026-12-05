//! Rasterises every SVG in assets/icons into A8 masks (16, 20, 24 logical px at scale 1 and 2)
//! and writes `icons.bin` (all masks, concatenated) and `icons_gen.rs` (enum + offset table).

use std::fmt::Write as _;
use std::path::PathBuf;

const SIZES: [u32; 5] = [16, 20, 24, 32, 40];
const SCALES: [u32; 2] = [1, 2];

fn pascal(name: &str) -> String {
    name.split('-')
        .map(|p| {
            let mut c = p.chars();
            c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default()
        })
        .collect()
}

fn main() {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets/icons");
    println!("cargo:rerun-if-changed={}", dir.display());
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());

    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "svg"))
        .collect();
    files.sort();

    let mut bin: Vec<u8> = Vec::new();
    let mut variants = String::new();
    let mut names = String::new();
    let mut table = String::new();
    for (i, f) in files.iter().enumerate() {
        let stem = f.file_stem().unwrap().to_string_lossy().into_owned();
        let data = std::fs::read(f).unwrap();
        let tree = resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default()).unwrap();
        let sz = tree.size();
        let _ = writeln!(variants, "    {},", pascal(&stem));
        let _ = writeln!(names, "        Icon::{} => \"{}\",", pascal(&stem), stem);
        let _ = write!(table, "    [");
        for &s in &SIZES {
            for &sc in &SCALES {
                let px = s * sc;
                let mut pm = resvg::tiny_skia::Pixmap::new(px, px).unwrap();
                let t = resvg::tiny_skia::Transform::from_scale(px as f32 / sz.width(), px as f32 / sz.height());
                resvg::render(&tree, t, &mut pm.as_mut());
                let off = bin.len();
                bin.extend(pm.pixels().iter().map(|p| p.alpha()));
                let _ = write!(table, "({off}, {px}), ");
            }
        }
        let _ = writeln!(table, "], // {i} {stem}");
    }
    let n = files.len();
    let src = format!(
        "#[derive(Clone, Copy, Debug, PartialEq, Eq)]\n#[repr(u8)]\npub enum Icon {{\n{variants}}}\n\
         impl Icon {{\n    pub fn name(self) -> &'static str {{\n        match self {{\n{names}        }}\n    }}\n}}\n\
         /// Per icon: for each of SIZES x SCALES, (byte offset into icons.bin, side in physical px).\n\
         pub(crate) static TABLE: [[(u32, u32); 10]; {n}] = [\n{table}];\n"
    );
    std::fs::write(out.join("icons_gen.rs"), src).unwrap();
    std::fs::write(out.join("icons.bin"), bin).unwrap();
}
