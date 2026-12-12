use std::{
    env, fs,
    path::{Path, PathBuf},
};

use super::{Action, App};

pub(super) const TILE_SIZE: i32 = 40;
pub(super) const STATUS_SIZE: i32 = 20;
pub(super) const LOGO: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/logo.bgra"));

pub(super) fn tile<'a>(action: &Action, brave: Option<&'a [u8]>) -> Option<&'a [u8]> {
    Some(match action {
        Action::App(app) | Action::DockApp(app) => match app {
            App::Files => include_bytes!(concat!(env!("OUT_DIR"), "/files.bgra")),
            App::Terminal => include_bytes!(concat!(env!("OUT_DIR"), "/terminal.bgra")),
            App::Editor => include_bytes!(concat!(env!("OUT_DIR"), "/editor.bgra")),
            App::Media => include_bytes!(concat!(env!("OUT_DIR"), "/media.bgra")),
            App::BraveOrigin => return brave,
            App::Settings => include_bytes!(concat!(env!("OUT_DIR"), "/settings.bgra")),
        },
        _ => return None,
    })
}

pub(super) fn desktop_icon(id: &str) -> Option<Vec<u8>> {
    let data_home = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")));
    let data_dirs = env::var_os("XDG_DATA_DIRS")
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let roots: Vec<_> = data_home
        .into_iter()
        .chain(env::split_paths(&data_dirs).filter(|path| path.is_absolute()))
        .collect();
    let desktop = roots.iter().find_map(|root| {
        fs::read_to_string(root.join("applications").join(format!("{id}.desktop"))).ok()
    })?;
    let icon = desktop
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| line.strip_prefix("Icon=").map(str::trim))?;
    let path = Path::new(icon);
    if path.is_absolute() {
        return load_icon(path);
    }
    if path.file_name()?.to_str()? != icon {
        return None;
    }
    let name = if icon.ends_with(".png") {
        icon.into()
    } else {
        format!("{icon}.png")
    };
    for root in roots {
        for size in [48, 64, 96, 128, 256, 512, 32, 24, 16] {
            let path = root
                .join(format!("icons/hicolor/{size}x{size}/apps"))
                .join(&name);
            if let Some(icon) = load_icon(&path) {
                return Some(icon);
            }
        }
        if let Some(icon) = load_icon(&root.join("pixmaps").join(&name)) {
            return Some(icon);
        }
    }
    None
}

fn load_icon(path: &Path) -> Option<Vec<u8>> {
    load_sized(path, TILE_SIZE)
}

fn load_sized(path: &Path, size: i32) -> Option<Vec<u8>> {
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > 4 * 1024 * 1024 {
        return None;
    }
    crate::icon_image::from_png(&fs::read(path).ok()?, size as u32).ok()
}

pub(super) fn status_icon(name: &str) -> Option<Vec<u8>> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return None;
    }
    let name = format!("{}.png", name.trim_end_matches(".png"));
    for root in ["/usr/local/share", "/usr/share"] {
        for size in [22, 24, 32, 48, 16, 64, 128] {
            for category in ["status", "apps"] {
                let path = Path::new(root)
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
