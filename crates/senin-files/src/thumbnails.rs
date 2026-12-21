//! Decode at most one visible file at a time and reuse the result at all icon sizes.
use crate::{
    icons::{resize, FileIcon, IconSize, Raster},
    media_kind, MediaKind,
};
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        mpsc::{self, Receiver},
        OnceLock,
    },
    thread,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Source {
    kind: MediaKind,
    inode: u64,
    modified: (i64, i64),
    bytes: u64,
}

impl Source {
    pub fn new(path: &Path) -> Option<Self> {
        media_kind(path)?;
        Self::from_metadata(path, &fs::symlink_metadata(path).ok()?)
    }

    pub fn from_metadata(path: &Path, info: &fs::Metadata) -> Option<Self> {
        let kind = media_kind(path)?;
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
pub struct Previews {
    cache: BTreeMap<PathBuf, (Source, Option<Preview>)>,
    pending: Option<Receiver<ResultItem>>,
}

impl Previews {
    pub fn artwork(
        &self,
        path: &Path,
        folder: bool,
        media: Option<Source>,
        size: IconSize,
    ) -> &Raster {
        if let Some(source) = media {
            if let Some((cached, Some(preview))) = self.cache.get(path) {
                if *cached == source {
                    return preview.image(size);
                }
            }
        }
        FileIcon::for_path(path, folder).image(size)
    }

    pub fn resolved(&self, path: &Path, source: Source) -> bool {
        self.cache
            .get(path)
            .is_some_and(|(cached, _)| *cached == source)
    }

    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn request<'a>(
        &mut self,
        visible: impl Iterator<Item = (&'a Path, Option<Source>)> + Clone,
    ) {
        if self.pending.is_some() {
            return;
        }
        let Some((path, source)) = visible.clone().find_map(|(path, media)| {
            let source = media?;
            (!self.resolved(path, source)).then(|| (path.to_owned(), source))
        }) else {
            return;
        };
        // Keep the visible page when scrolling a large directory. Store failures
        // until the file changes so corrupt videos don't loop through FFmpeg.
        if self.cache.len() >= visible.clone().count().max(128) {
            self.cache
                .retain(|path, _| visible.clone().any(|(p, _)| p == path));
        }
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        thread::spawn(move || {
            let image = Preview::decode(&path, source.kind);
            let _ = tx.send((path, source, image));
        });
    }

    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        match rx.try_recv() {
            Ok((path, source, image)) => {
                self.cache.insert(path, (source, image));
            }
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => {}
        }
        self.pending = None;
        true
    }
}

pub fn dimensions(size: IconSize) -> (u32, u32) {
    let h = size.pixels();
    ((h * 19 / 24) * 2 + 2, h + 2)
}

struct Preview {
    original: Raster,
    scaled: [OnceLock<Raster>; 5],
}

impl Preview {
    fn decode(path: &Path, kind: MediaKind) -> Option<Self> {
        let (w, h) = dimensions(IconSize::ExtraLarge);
        let frame = senin_ui::thumbnail(path, w - 2, h - 2)?;
        let image = senin_ui::frame_thumbnail(&frame, kind == MediaKind::Video);
        Some(Self {
            original: Raster::new(image),
            scaled: Default::default(),
        })
    }

    fn image(&self, size: IconSize) -> &Raster {
        if size == IconSize::ExtraLarge {
            return &self.original;
        }
        self.scaled[size as usize].get_or_init(|| {
            let (w, h) = dimensions(size);
            Raster::new(resize(self.original.rgba(), w, h))
        })
    }
}
