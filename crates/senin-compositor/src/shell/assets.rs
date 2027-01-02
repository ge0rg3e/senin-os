use std::{
    env, fs,
    path::{Path, PathBuf},
};

use super::{Action, App};

pub(crate) const TILE_SIZE: i32 = 40;
pub(super) const STATUS_SIZE: i32 = 20;
pub(super) const LOGO: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/logo.bgra"));

pub(super) fn start_logo(light: bool) -> &'static [u8] {
    if !light {
        return LOGO;
    }
    static DARK: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    DARK.get_or_init(|| {
        let mut pixels = LOGO.to_vec();
        for pixel in pixels.chunks_exact_mut(4) {
            let alpha = pixel[3];
            pixel[..3].fill(alpha / 8);
        }
        pixels
    })
}

pub(super) fn tile<'a>(action: &Action, browser: Option<&'a [u8]>) -> Option<&'a [u8]> {
    Some(match action {
        Action::App(app) | Action::DockApp(app) => match app {
            App::Files => include_bytes!(concat!(env!("OUT_DIR"), "/files.bgra")),
            App::Terminal => include_bytes!(concat!(env!("OUT_DIR"), "/terminal.bgra")),
            App::Editor => include_bytes!(concat!(env!("OUT_DIR"), "/editor.bgra")),
            App::Media => include_bytes!(concat!(env!("OUT_DIR"), "/media.bgra")),
            App::Browser => return browser,
            App::Software => include_bytes!(concat!(env!("OUT_DIR"), "/software.bgra")),
            App::TaskManager => include_bytes!(concat!(env!("OUT_DIR"), "/task-manager.bgra")),
            App::Calendar => include_bytes!(concat!(env!("OUT_DIR"), "/calendar.bgra")),
            App::Calculator => include_bytes!(concat!(env!("OUT_DIR"), "/calculator.bgra")),
            App::Settings => include_bytes!(concat!(env!("OUT_DIR"), "/settings.bgra")),
        },
        _ => return None,
    })
}

fn icon_roots() -> Vec<PathBuf> {
    let data_home = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")));
    let data_dirs = env::var_os("XDG_DATA_DIRS")
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    data_home
        .into_iter()
        .chain(env::split_paths(&data_dirs).filter(|path| path.is_absolute()))
        .collect()
}

pub(super) fn desktop_icon(id: &str) -> Option<Vec<u8>> {
    let roots = icon_roots();
    let desktop = roots.iter().find_map(|root| {
        fs::read_to_string(root.join("applications").join(format!("{id}.desktop"))).ok()
    })?;
    launcher_icon(&desktop, id)
}

pub(super) fn entry_value<'a>(desktop: &'a str, key: &str) -> Option<&'a str> {
    desktop
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| line.strip_prefix(key).map(str::trim))
        .filter(|value| !value.is_empty())
}

pub(super) fn launcher_icon(desktop: &str, id: &str) -> Option<Vec<u8>> {
    let icon = entry_value(desktop, "Icon=").unwrap_or(id);
    let path = Path::new(icon);
    if path.is_absolute() {
        load_icon(path)
    } else {
        named_icon(icon, icon_roots())
    }
    .or_else(|| (icon != id).then(|| named_icon(id, icon_roots())).flatten())
}

// Notification clients can supply arbitrary paths. Only search known icon directories.
pub(super) fn notification_icon(icon: &str) -> Option<Vec<u8>> {
    let name = Path::new(icon).file_name()?.to_str()?;
    named_icon(name, icon_roots())
}

fn named_icon(icon: &str, roots: Vec<PathBuf>) -> Option<Vec<u8>> {
    if Path::new(icon).file_name()?.to_str()? != icon {
        return None;
    }
    let stem = icon
        .strip_suffix(".png")
        .or_else(|| icon.strip_suffix(".svg"))
        .unwrap_or(icon);
    let png = format!("{stem}.png");
    let svg = format!("{stem}.svg");
    for root in roots {
        let theme = root.join("icons/hicolor");
        for size in [48, 64, 96, 128, 256, 512, 32, 24, 16] {
            if let Some(icon) = load_icon(&theme.join(format!("{size}x{size}/apps")).join(&png)) {
                return Some(icon);
            }
        }
        for path in [
            theme.join("scalable/apps").join(&svg),
            root.join("pixmaps").join(&png),
            root.join("pixmaps").join(&svg),
            root.join("icons").join(&png),
            root.join("icons").join(&svg),
        ] {
            if let Some(icon) = load_icon(&path) {
                return Some(icon);
            }
        }
    }
    None
}

fn load_icon(path: &Path) -> Option<Vec<u8>> {
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
    {
        return load_sized(path, TILE_SIZE);
    }
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > 4 * 1024 * 1024 {
        return None;
    }
    // A launcher icon must be self-contained. Never follow SVG file references.
    use resvg::usvg;
    let mut options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_string: Box::new(|_, _| None),
            resolve_data: Box::new(|_, _, _| None),
        },
        ..Default::default()
    };
    let svg = fs::read_to_string(path).ok()?;
    if svg.contains("<text") {
        static FONTS: std::sync::OnceLock<std::sync::Arc<usvg::fontdb::Database>> =
            std::sync::OnceLock::new();
        options.fontdb = FONTS
            .get_or_init(|| {
                let mut db = usvg::fontdb::Database::new();
                for path in [
                    super::FONT,
                    "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
                ] {
                    if let Ok(data) = fs::read(path) {
                        db.load_font_data(data);
                    }
                }
                db.set_sans_serif_family("DejaVu Sans");
                db.set_serif_family("DejaVu Serif");
                std::sync::Arc::new(db)
            })
            .clone();
        options.font_family = "DejaVu Sans".into();
    }
    let tree = usvg::Tree::from_str(&svg, &options).ok()?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let d = TILE_SIZE as f32;
    let scale = d / w.max(h);
    let transform = tiny_skia::Transform::from_scale(scale, scale)
        .post_translate((d - w * scale) * 0.5, (d - h * scale) * 0.5);
    let mut tile = tiny_skia::Pixmap::new(TILE_SIZE as u32, TILE_SIZE as u32)?;
    resvg::render(&tree, transform, &mut tile.as_mut());
    let mut pixels = tile.take();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    pixels.chunks_exact(4).any(|p| p[3] != 0).then_some(pixels)
}

fn load_sized(path: &Path, size: i32) -> Option<Vec<u8>> {
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > 4 * 1024 * 1024 {
        return None;
    }
    crate::icon_image::from_png(&fs::read(path).ok()?, size as u32).ok()
}

// App-provided theme directories are untrusted. Never block on a FIFO,
// follow an icon symlink or read more than the icon size limit.
fn tray_png(path: &Path) -> Option<Vec<u8>> {
    use std::{io::Read, os::unix::fs::OpenOptionsExt};
    const LIMIT: u64 = 4 * 1024 * 1024;
    let file = fs::File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > LIMIT || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    for dim in bytes.get(16..24)?.chunks_exact(4) {
        if u32::from_be_bytes(dim.try_into().ok()?) > 2048 {
            return None;
        }
    }
    crate::icon_image::from_png(&bytes, STATUS_SIZE as u32).ok()
}

pub(super) fn status_icon(name: &str, theme: &str) -> Option<Vec<u8>> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return None;
    }
    let name = format!("{}.png", name.trim_end_matches(".png"));
    // Chromium and Electron export a flat IconThemePath and no IconPixmap.
    let directory = Path::new(theme);
    if directory.is_absolute() {
        if let Some(bitmap) = tray_png(&directory.join(&name)) {
            return Some(bitmap);
        }
    }
    for root in icon_roots() {
        for size in [22, 24, 32, 48, 16, 64, 128] {
            for category in ["status", "apps"] {
                let path = root
                    .join(format!("icons/hicolor/{size}x{size}/{category}"))
                    .join(&name);
                if let Some(bitmap) = load_sized(&path, STATUS_SIZE) {
                    return Some(bitmap);
                }
            }
        }
    }
    None
}

// Dock images use premultiplied BGRA, while the Start and mixer canvases use RGBA.
pub(crate) fn tile_pixmap(image: &[u8]) -> Option<tiny_skia::Pixmap> {
    let size = tiny_skia::IntSize::from_wh(TILE_SIZE as u32, TILE_SIZE as u32)?;
    let mut rgba = image.to_vec();
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    tiny_skia::Pixmap::from_vec(rgba, size)
}

pub(super) fn task_icon(pixels: &mut [u8], width: i32, x: i32, y: i32, image: &[u8]) {
    let size = TILE_SIZE as u32;
    let Some(source) = tiny_skia::PixmapRef::from_bytes(image, size, size) else {
        return;
    };
    let mut scaled = tiny_skia::Pixmap::new(26, 26).unwrap();
    let scale = 26.0 / size as f32;
    scaled.draw_pixmap(
        0,
        0,
        source,
        &tiny_skia::PixmapPaint {
            quality: tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        },
        tiny_skia::Transform::from_scale(scale, scale),
        None,
    );
    draw(pixels, width, x, y, 26, scaled.data());
}

pub(super) fn draw(pixels: &mut [u8], width: i32, x: i32, y: i32, size: i32, image: &[u8]) {
    let row_width = size as usize * 4;
    for (row, source) in image.chunks_exact(row_width).enumerate() {
        let start = ((width * (y + row as i32) + x) * 4) as usize;
        let destination = &mut pixels[start..start + row_width];
        for (under, over) in destination.chunks_exact_mut(4).zip(source.chunks_exact(4)) {
            let inverse = 255 - u16::from(over[3]);
            for (under, over) in under.iter_mut().zip(over) {
                *under = (u16::from(*over) + u16::from(*under) * inverse / 255) as u8;
            }
        }
    }
}

pub(crate) fn argb_icon(width: i32, height: i32, data: &[u8], size: i32) -> Option<Vec<u8>> {
    if !(1..=512).contains(&width)
        || !(1..=512).contains(&height)
        || data.len() != (width * height * 4) as usize
    {
        return None;
    }
    let mut pixels = vec![0; (size * size * 4) as usize];
    let extent = width.max(height);
    for y in 0..size {
        for x in 0..size {
            let sx = (2 * x + 1) * extent / (2 * size) - (extent - width) / 2;
            let sy = (2 * y + 1) * extent / (2 * size) - (extent - height) / 2;
            if !(0..width).contains(&sx) || !(0..height).contains(&sy) {
                continue;
            }
            let src = ((sy * width + sx) * 4) as usize;
            let dst = ((y * size + x) * 4) as usize;
            let alpha = data[src];
            pixels[dst + 3] = alpha;
            for c in 0..3 {
                pixels[dst + c] = (u16::from(data[src + 3 - c]) * u16::from(alpha) / 255) as u8;
            }
        }
    }
    Some(pixels)
}

#[cfg(test)]
mod tray_tests {
    use super::*;

    #[test]
    fn resolves_private_tray_icon_and_rejects_traversal() {
        let dir = env::temp_dir().join(format!("senin-tray-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let theme = dir.to_str().unwrap();
        let mut icon = tiny_skia::Pixmap::new(32, 32).unwrap();
        icon.fill(tiny_skia::Color::WHITE);
        icon.save_png(dir.join("status_icon_0.png")).unwrap();
        let pixels = status_icon("status_icon_0", theme).unwrap();
        assert_eq!(pixels.len(), (STATUS_SIZE * STATUS_SIZE * 4) as usize);
        assert_eq!(pixels[pixels.len() / 2 + 40], 255);
        assert_eq!(status_icon("status_icon_0.png", theme).unwrap(), pixels);
        assert!(status_icon("../status_icon_0", theme).is_none());
        std::os::unix::fs::symlink("status_icon_0.png", dir.join("linked.png")).unwrap();
        assert!(tray_png(&dir.join("linked.png")).is_none());
        fs::remove_dir_all(dir).unwrap();
    }
}
