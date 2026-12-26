//! Decode at most one visible file at a time and reuse the result at all icon sizes.
mod cache;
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
    device: u64,
    inode: u64,
    changed: (i64, i64),
    modified: (i64, i64),
    bytes: u64,
}

impl Source {
    pub fn new(path: &Path) -> Option<Self> {
        if media_kind(path)? == MediaKind::Audio {
            return None;
        }
        Self::from_metadata(path, &fs::symlink_metadata(path).ok()?)
    }

    pub fn from_metadata(path: &Path, info: &fs::Metadata) -> Option<Self> {
        let kind = media_kind(path)?;
        if kind == MediaKind::Audio {
            return None;
        }
        (info.is_file() && info.len() > 0).then_some(Self {
            kind,
            device: info.dev(),
            inode: info.ino(),
            changed: (info.ctime(), info.ctime_nsec()),
            modified: (info.mtime(), info.mtime_nsec()),
            bytes: info.len(),
        })
    }
}

type ResultItem = (PathBuf, Source, Option<Preview>);

// Read a bounded first page alongside directory enumeration so a warm
// folder paints with real thumbnails from the first frame.
pub struct Warm(Vec<ResultItem>);
impl Warm {
    pub fn load<'a>(entries: impl Iterator<Item = (&'a Path, Option<Source>)>) -> Self {
        Self(
            entries
                .filter_map(|(path, media)| Some((path, media?)))
                .take(128)
                .filter_map(|(path, source)| {
                    let frame = source.cached()?;
                    Some((
                        path.to_owned(),
                        source,
                        Some(Preview::new(&frame, source.kind)),
                    ))
                })
                .collect(),
        )
    }
}

#[derive(Default)]
pub struct Previews {
    cache: BTreeMap<PathBuf, (Source, Option<Preview>)>,
    pending: Option<Receiver<Warm>>,
}

impl Previews {
    pub fn warm(&mut self, warm: Warm) {
        if self.cache.len() + warm.0.len() > 256 {
            self.cache.clear();
        }
        for (path, source, image) in warm.0 {
            if !self.resolved(&path, source) {
                self.cache.insert(path, (source, image));
            }
        }
    }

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
        let mut missing = visible.clone().filter_map(|(path, media)| {
            let source = media?;
            (!self.resolved(path, source)).then(|| (path.to_owned(), source))
        });
        let Some((path, source)) = missing.next() else {
            return;
        };
        // A scroll can reveal a whole page of disk hits. Read those in one
        // pass instead of spending a UI poll interval per cached file.
        let rest: Vec<_> = missing.take(127).collect();
        // Keep the visible page when scrolling a large directory. Store failures
        // until the file changes so corrupt videos don't loop through FFmpeg.
        if self.cache.len() >= visible.clone().count().max(128) {
            self.cache
                .retain(|path, _| visible.clone().any(|(p, _)| p == path));
        }
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        thread::spawn(move || {
            let frame = source.cached();
            let mut batch = Vec::new();
            if frame.is_some() {
                batch = Warm::load(rest.iter().map(|(p, s)| (p.as_path(), Some(*s)))).0;
            }
            let image = frame
                .or_else(|| source.frame(&path))
                .map(|f| Preview::new(&f, source.kind));
            batch.push((path, source, image));
            let _ = tx.send(Warm(batch));
        });
    }

    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        match rx.try_recv() {
            Ok(batch) => {
                for (path, source, image) in batch.0 {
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

pub fn dimensions(size: IconSize) -> (u32, u32) {
    let h = size.pixels();
    ((h * 19 / 24) * 2 + 2, h + 2)
}

struct Preview {
    original: Raster,
    scaled: [OnceLock<Raster>; 5],
}

impl Preview {
    fn new(frame: &tiny_skia::Pixmap, kind: MediaKind) -> Self {
        let image = senin_ui::frame_thumbnail(frame, kind == MediaKind::Video);
        Self {
            original: Raster::new(image),
            scaled: Default::default(),
        }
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
