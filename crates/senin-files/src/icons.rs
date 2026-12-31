//! Shared artwork for Files, desktop tiles and their drag previews.
use std::{path::Path, sync::OnceLock};
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

pub struct Raster {
    rgba: Pixmap,
    bgra: OnceLock<Vec<u8>>,
}

impl Raster {
    pub(crate) fn new(rgba: Pixmap) -> Self {
        Self {
            rgba,
            bgra: OnceLock::new(),
        }
    }

    pub fn rgba(&self) -> &Pixmap {
        &self.rgba
    }

    // The compositor takes premultiplied BGRA, while native clients use RGBA.
    pub fn bgra(&self) -> &[u8] {
        self.bgra.get_or_init(|| {
            let mut pixels = self.rgba.data().to_vec();
            for pixel in pixels.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            pixels
        })
    }
}

pub(crate) fn resize(source: &Pixmap, width: u32, height: u32) -> Pixmap {
    let mut image = Pixmap::new(width, height).unwrap();
    image.draw_pixmap(
        0,
        0,
        source.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bicubic,
            ..Default::default()
        },
        Transform::from_scale(
            width as f32 / source.width() as f32,
            height as f32 / source.height() as f32,
        ),
        None,
    );
    image
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IconSize {
    List,
    Small,
    Medium,
    Large,
    ExtraLarge,
}

impl IconSize {
    pub fn pixels(self) -> u32 {
        [24, 32, 40, 48, 64][self as usize]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FileIcon(usize);

include!(concat!(env!("OUT_DIR"), "/conflux.rs"));

impl FileIcon {
    fn lookup(name: &str) -> Option<Self> {
        NAMES
            .binary_search_by_key(&name, |(key, _)| *key)
            .ok()
            .map(|i| Self(NAMES[i].1))
    }

    pub fn place(name: &str) -> Self {
        Self::lookup(&format!("places/{name}"))
            .unwrap_or_else(|| Self::lookup("places/folder").unwrap())
    }

    pub fn for_path(path: &Path, folder: bool) -> Self {
        if folder {
            if path == Path::new("/") {
                return Self::place("folder-root");
            }
            if std::env::var_os("HOME").as_deref() == Some(path.as_os_str()) {
                return Self::place("user-home");
            }
            return Self::place(
                match path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                {
                    "Desktop" => "user-desktop",
                    "Documents" => "folder-documents",
                    "Downloads" => "folder-download",
                    "Pictures" => "folder-pictures",
                    "Videos" => "folder-videos",
                    "Music" => "folder-music",
                    "Templates" => "folder-templates",
                    "Public" => "folder-public",
                    "Projects" => "folder-projects",
                    "Games" => "folder-games",
                    "Code" | "src" => "folder-code",
                    "GitHub" => "folder-github",
                    "Steam" => "folder-steam",
                    "Dropbox" => "folder-dropbox",
                    "OneDrive" => "folder-onedrive",
                    "Cloud" => "folder-cloud",
                    "Android" => "folder-android",
                    ".git" => "folder-git",
                    "tmp" => "folder-temp",
                    _ => "folder",
                },
            );
        }
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let types = file_types();
        // Prefer compound suffixes such as .tar.gz over the final extension.
        if let Some(icon) = types.get(&name).or_else(|| {
            name.match_indices('.')
                .find_map(|(i, _)| types.get(&name[i..]))
        }) {
            return *icon;
        }
        Self::lookup(match super::media_kind(path) {
            Some(super::MediaKind::Image) => "mimes/image-x-generic",
            Some(super::MediaKind::Video) => "mimes/video-x-generic",
            Some(super::MediaKind::Audio) => "mimes/audio-x-generic",
            None => "mimes/application-octet-stream",
        })
        .unwrap()
    }

    pub fn image(self, size: IconSize) -> &'static Raster {
        static CACHE: [[OnceLock<Raster>; 5]; IMAGES.len()] =
            [const { [const { OnceLock::new() }; 5] }; IMAGES.len()];
        CACHE[self.0][size as usize].get_or_init(|| {
            Raster::new(
                Pixmap::decode_png(IMAGES[self.0][size as usize]).expect("built-in Conflux icon"),
            )
        })
    }
}

// Read the installed shared-mime-info database once. Only use filename rules,
// never open a user's file to identify its icon during painting.
fn file_types() -> &'static std::collections::HashMap<String, FileIcon> {
    use std::collections::HashMap;
    static TYPES: OnceLock<HashMap<String, FileIcon>> = OnceLock::new();
    TYPES.get_or_init(|| {
        let mut types = HashMap::new();
        // Debian also maps .ts to Qt translations and MPEG transport streams.
        let typescript = FileIcon::lookup("mimes/text-x-typescript").unwrap();
        types.insert(".ts".to_owned(), typescript);
        let globs = std::fs::read_to_string("/usr/share/mime/globs2").unwrap_or_default();
        for line in globs.lines().filter(|s| !s.starts_with('#')) {
            let mut fields = line.split(':');
            let (Some(_), Some(mime), Some(pattern)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let key = if pattern.starts_with("*.") {
                &pattern[1..]
            } else {
                pattern
            };
            if key.contains(['*', '?', '[']) {
                continue;
            }
            if let Some(icon) = FileIcon::lookup(&format!("mimes/{}", mime.replace('/', "-"))) {
                types.entry(key.to_ascii_lowercase()).or_insert(icon);
            }
        }
        // Keep common formats available in minimal sessions without the MIME database.
        for (keys, mime) in [
            (".txt .log", "text-plain"),
            (".pdf", "application-pdf"),
            (".deb .senin", "application-x-deb"),
            (".zip", "application-zip"),
            (".tar.gz .tgz", "application-x-compressed-tar"),
            (".json", "application-json"),
            (".rs", "text-rust"),
            (".py", "text-x-python"),
            (".md", "text-markdown"),
            (".sh", "application-x-shellscript"),
            (".toml", "application-toml"),
            (".png", "image-png"),
            (".jpg .jpeg", "image-jpeg"),
            ("makefile", "text-x-makefile"),
        ] {
            let icon = FileIcon::lookup(&format!("mimes/{mime}")).unwrap();
            for key in keys.split_whitespace() {
                types.entry(key.into()).or_insert(icon);
            }
        }
        types
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_extensions_aliases_and_places() {
        let file = |name: &str| FileIcon::for_path(Path::new(name), false);
        for (name, icon) in [
            ("a.PDF", "application-pdf"),
            ("main.rs", "text-rust"),
            ("drizzle.config.ts", "text-x-typescript"),
            ("package.DEB", "application-x-deb"),
            ("package.SENIN", "application-x-deb"),
            ("file.TAR.GZ", "application-x-compressed-tar"),
            ("plain.txt", "text-x-generic"),
            ("file.unrecognized-extension", "application-octet-stream"),
        ] {
            assert_eq!(
                file(name),
                FileIcon::lookup(&format!("mimes/{icon}")).unwrap(),
                "{name}"
            );
        }
        assert_eq!(
            FileIcon::for_path(Path::new("/test/Downloads"), true),
            FileIcon::place("folder-download")
        );
        assert_ne!(
            FileIcon::place("folder-download"),
            FileIcon::place("folder")
        );
        assert_eq!(
            FileIcon::for_path(Path::new("/test/folder.pdf"), true),
            FileIcon::place("folder")
        );
    }

    #[test]
    fn renders_transparent_rasters_in_both_pixel_formats() {
        for name in [
            "places/folder",
            "places/user-home",
            "mimes/application-pdf",
            "mimes/image-png",
        ] {
            for size in [
                IconSize::List,
                IconSize::Small,
                IconSize::Medium,
                IconSize::Large,
                IconSize::ExtraLarge,
            ] {
                let icon = FileIcon::lookup(name).unwrap().image(size);
                let rgba = icon.rgba();
                assert_eq!(
                    (rgba.width(), rgba.height()),
                    (size.pixels(), size.pixels())
                );
                assert!(rgba.pixels().iter().any(|p| p.alpha() == 0));
                assert!(rgba.pixels().iter().any(|p| p.alpha() == 255));
                for (src, dst) in rgba.data().chunks_exact(4).zip(icon.bgra().chunks_exact(4)) {
                    assert_eq!(dst, [src[2], src[1], src[0], src[3]]);
                }
            }
        }
    }
}
