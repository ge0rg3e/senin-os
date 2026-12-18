use super::{Entry, IconSize, Point, Rectangle};
use crate::shell::{assets, corner_coverage, rounded};
use senin_files::{media_kind, MediaKind};
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
    thread,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Source {
    kind: MediaKind,
    inode: u64,
    modified: (i64, i64),
    bytes: u64,
}

impl Source {
    pub(super) fn new(path: &Path) -> Option<Self> {
        let kind = media_kind(path)?;
        let info = fs::symlink_metadata(path).ok()?;
        (info.is_file() && info.len() > 0).then_some(Self {
            kind,
            inode: info.ino(),
            modified: (info.mtime(), info.mtime_nsec()),
            bytes: info.len(),
        })
    }
}

type ResultItem = (PathBuf, Source, Option<Preview>);

#[derive(Default)]
pub(super) struct Previews {
    cache: BTreeMap<PathBuf, (Source, Option<Preview>)>,
    pending: Option<Receiver<ResultItem>>,
}

impl Previews {
    pub(super) fn retain(&mut self, entries: &[Entry]) {
        self.cache.retain(|path, (source, _)| {
            entries
                .iter()
                .any(|e| e.path == *path && e.media == Some(*source))
        });
    }

    pub(super) fn get(&self, entry: &Entry) -> Option<&Preview> {
        let (source, image) = self.cache.get(&entry.path)?;
        if entry.media != Some(*source) {
            return None;
        }
        image.as_ref()
    }

    pub(super) fn request(&mut self, entries: &[Entry], slots: &[Option<usize>]) {
        if self.pending.is_some() {
            return;
        }
        let mut visible = slots.iter().flatten().map(|&i| &entries[i]);
        let Some((path, source)) = visible.find_map(|e| {
            let source = e.media?;
            (!self.cache.contains_key(&e.path)).then(|| (e.path.clone(), source))
        }) else {
            return;
        };
        // Keep only the current page when scrolling large directories.
        if self.cache.len() >= slots.len().max(128) {
            self.cache
                .retain(|path, _| slots.iter().flatten().any(|&i| entries[i].path == *path));
        }
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        thread::spawn(move || {
            let image = Preview::decode(&path, source.kind, IconSize::ExtraLarge);
            let _ = tx.send((path, source, image));
        });
    }

    pub(super) fn poll(&mut self, entries: &[Entry]) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        match rx.try_recv() {
            Ok((path, source, image)) => {
                if entries
                    .iter()
                    .any(|e| e.path == path && e.media == Some(source))
                {
                    // Cache failures too, until the file changes.
                    self.cache.insert(path, (source, image));
                }
            }
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => {}
        }
        self.pending = None;
        true
    }
}

pub(in crate::shell) struct Preview {
    image: tiny_skia::Pixmap,
    video: bool,
}

impl Preview {
    pub(in crate::shell) fn thumbnail(path: &Path) -> Option<tiny_skia::Pixmap> {
        let mut image = Self::decode(path, media_kind(path)?, IconSize::default())?.image;
        for px in image.data_mut().chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        Some(image)
    }
    fn decode(path: &Path, kind: MediaKind, size: IconSize) -> Option<Self> {
        let super::Size { w, h } = size.preview();
        let mut image = senin_ui::thumbnail(path, w as u32, h as u32)?;
        for (i, pixel) in image.data_mut().chunks_exact_mut(4).enumerate() {
            pixel.swap(0, 2);
            let x = i as i32 % w;
            let y = i as i32 / w;
            let coverage = corner_coverage(5, 5 - x.min(w - 1 - x), 5 - y.min(h - 1 - y));
            let alpha = u16::from(pixel[3]) * coverage / 255;
            for value in &mut pixel[..3] {
                *value = (u16::from(*value) * alpha / 255) as u8;
            }
            pixel[3] = alpha as u8;
        }
        Some(Self {
            image,
            video: kind == MediaKind::Video,
        })
    }

    pub(super) fn draw(&self, pixels: &mut [u8], stride: i32, origin: Point, size: IconSize) {
        let super::Size { w, h } = size.preview();
        let x = origin.x + (size.tile().w - w) / 2;
        let y = origin.y + 8;
        rounded(
            pixels,
            stride,
            Rectangle::new((x - 1, y - 1).into(), (w + 2, h + 2).into()),
            6,
            [175, 185, 196, 255],
        );
        rounded(
            pixels,
            stride,
            Rectangle::new((x, y).into(), (w, h).into()),
            5,
            [28, 32, 39, 255],
        );
        // Resize the cached frame, so switching sizes never restarts FFmpeg.
        let scaled;
        let image = if self.image.height() == h as u32 {
            &self.image
        } else {
            let mut image = tiny_skia::Pixmap::new(w as u32, h as u32).unwrap();
            image.draw_pixmap(
                0,
                0,
                self.image.as_ref(),
                &tiny_skia::PixmapPaint {
                    quality: tiny_skia::FilterQuality::Bicubic,
                    ..Default::default()
                },
                tiny_skia::Transform::from_scale(
                    w as f32 / self.image.width() as f32,
                    h as f32 / self.image.height() as f32,
                ),
                None,
            );
            scaled = image;
            &scaled
        };
        assets::draw(pixels, stride, x, y, w, image.data());
        if self.video {
            rounded(
                pixels,
                stride,
                Rectangle::new((x + w - 19, y + h - 19).into(), (16, 16).into()),
                8,
                [16, 20, 27, 255],
            );
            for dx in 0..6 {
                let half = (6 - dx) / 2;
                rounded(
                    pixels,
                    stride,
                    Rectangle::new(
                        (x + w - 13 + dx, y + h - 11 - half).into(),
                        (1, 2 * half + 1).into(),
                    ),
                    0,
                    [255; 4],
                );
            }
        }
    }
}
