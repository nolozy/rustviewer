//! Dev tool: render SVG artwork into PNG / ICO / raw RGBA assets.
//! Usage:
//!   cargo run --release --example make_assets -- icon <icon.svg> <out_dir>
//!   cargo run --release --example make_assets -- png <in.svg> <out.png> <width> <height>

use std::path::Path;

use resvg::{tiny_skia, usvg};

fn render(svg: &Path, w: u32, h: u32) -> image::RgbaImage {
    let data = std::fs::read(svg).expect("read svg");
    let mut opt = usvg::Options::default();
    opt.fontdb_mut().load_system_fonts();
    opt.resources_dir = svg.parent().map(|p| p.to_path_buf());
    let tree = usvg::Tree::from_data(&data, &opt).expect("parse svg");
    let mut pm = tiny_skia::Pixmap::new(w, h).unwrap();
    let s = tree.size();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(w as f32 / s.width(), h as f32 / s.height()),
        &mut pm.as_mut(),
    );
    let mut out = image::RgbaImage::new(w, h);
    for (i, p) in pm.pixels().iter().enumerate() {
        let c = p.demultiply();
        out.as_mut()[i * 4..i * 4 + 4].copy_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("icon") => {
            let svg = Path::new(&args[2]);
            let out = Path::new(&args[3]);
            std::fs::create_dir_all(out).unwrap();
            render(svg, 512, 512).save(out.join("icon_512.png")).unwrap();
            render(svg, 256, 256).save(out.join("icon.png")).unwrap();
            let rgba64 = render(svg, 64, 64);
            std::fs::write(out.join("icon_64.rgba"), rgba64.as_raw()).unwrap();
            let frames: Vec<image::codecs::ico::IcoFrame> = [16u32, 20, 24, 32, 40, 48, 64, 128, 256]
                .iter()
                .map(|&s| {
                    let img = render(svg, s, s);
                    image::codecs::ico::IcoFrame::as_png(img.as_raw(), s, s, image::ExtendedColorType::Rgba8)
                        .unwrap()
                })
                .collect();
            let f = std::fs::File::create(out.join("icon.ico")).unwrap();
            image::codecs::ico::IcoEncoder::new(f).encode_images(&frames).unwrap();
            println!("icon assets written to {}", out.display());
        }
        Some("png") => {
            let w: u32 = args[4].parse().unwrap();
            let h: u32 = args[5].parse().unwrap();
            render(Path::new(&args[2]), w, h).save(&args[3]).unwrap();
            println!("wrote {}", args[3]);
        }
        _ => eprintln!("usage: make_assets icon <svg> <dir> | png <svg> <out.png> <w> <h>"),
    }
}
