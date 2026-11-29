//! Renders `assets/logo.svg` to the PNGs the app uses and, on Windows, builds it into the exe
//! so Explorer, shortcuts and the taskbar show it. Also renders each `assets/icons/*.svg` to a
//! white RGBA image the UI tints at run time.

use std::env;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use resvg::{tiny_skia, usvg};

const LOGO: &str = "assets/logo.svg";
const SIZES: [u32; 3] = [32, 64, 256];
const ICONS: &str = "assets/icons";
/// Pixels per side of each UI icon; drawn at about 16 points, so sharp up to 3x scaling.
const ICON_SIZE: u32 = 48;

type BuildResult<T> = Result<T, Box<dyn Error>>;

fn main() -> BuildResult<()> {
    println!("cargo:rerun-if-changed={LOGO}");
    let out = PathBuf::from(env::var("OUT_DIR")?);
    let tree = usvg::Tree::from_data(&fs::read(LOGO)?, &usvg::Options::default())?;
    let pngs = SIZES
        .iter()
        .map(|&size| render(&tree, size))
        .collect::<BuildResult<Vec<_>>>()?;
    fs::write(out.join("logo-256.png"), &pngs[2])?;
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_icon(&out.join("logo.ico"), &pngs)?;
    }
    render_icons(&out.join("icons"))
}

/// Writes `<name>.rgba` (premultiplied, `ICON_SIZE` square) for every SVG in `ICONS`.
fn render_icons(dir: &Path) -> BuildResult<()> {
    println!("cargo:rerun-if-changed={ICONS}");
    fs::create_dir_all(dir)?;
    for entry in fs::read_dir(ICONS)? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "svg") {
            let svg = fs::read_to_string(&path)?.replace("currentColor", "#ffffff");
            let tree = usvg::Tree::from_str(&svg, &usvg::Options::default())?;
            let name = path.file_stem().ok_or("icon without a name")?;
            let rgba = rasterize(&tree, ICON_SIZE)?.take();
            fs::write(dir.join(name).with_extension("rgba"), rgba)?;
        }
    }
    Ok(())
}

fn render(tree: &usvg::Tree, size: u32) -> BuildResult<Vec<u8>> {
    Ok(rasterize(tree, size)?.encode_png()?)
}

fn rasterize(tree: &usvg::Tree, size: u32) -> BuildResult<tiny_skia::Pixmap> {
    let mut pixmap = tiny_skia::Pixmap::new(size, size).ok_or("empty image size")?;
    let scale = size as f32 / tree.size().width();
    let transform = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(tree, transform, &mut pixmap.as_mut());
    Ok(pixmap)
}

fn embed_icon(path: &Path, pngs: &[Vec<u8>]) -> BuildResult<()> {
    let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
    for png in pngs {
        let image = ico::IconImage::read_png(png.as_slice())?;
        dir.add_entry(ico::IconDirEntry::encode(&image)?);
    }
    dir.write(fs::File::create(path)?)?;
    winresource::WindowsResource::new()
        .set_icon(path.to_str().ok_or("OUT_DIR is not UTF-8")?)
        .compile()?;
    Ok(())
}
