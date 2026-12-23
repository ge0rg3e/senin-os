//! Private, versioned cache of unframed premultiplied RGBA. A directory per
//! bucket keeps eviction local: 256 buckets × 8 frames × 25 KiB = 50 MiB.
use super::{dimensions, IconSize, Source};
use std::{
    fs::{self, File, OpenOptions},
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use tiny_skia::Pixmap;

const PER_BUCKET: usize = 8;

fn digest(value: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

fn directory() -> Option<PathBuf> {
    let root = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(root.join("senin/thumbnails/v1"))
}

fn size() -> (u32, u32) {
    let (w, h) = dimensions(IconSize::ExtraLarge);
    (w - 2, h - 2)
}

impl Source {
    fn slot(self, root: &Path) -> PathBuf {
        let id = digest((self.device, self.inode));
        root.join(format!("{:02x}", id & 255))
            .join(format!("{id:016x}.rgba"))
    }

    fn fingerprint(self) -> u64 {
        digest((
            self.device,
            self.inode,
            self.modified,
            self.changed,
            self.bytes,
        ))
    }

    fn read(self, root: &Path) -> Option<Pixmap> {
        let (w, h) = size();
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.slot(root))
            .ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() != u64::from(w * h * 4) + 16 {
            return None;
        }
        let mut header = [0; 16];
        file.read_exact(&mut header).ok()?;
        if header[..8] != self.fingerprint().to_le_bytes() {
            return None;
        }
        let mut frame = Pixmap::new(w, h)?;
        file.read_exact(frame.data_mut()).ok()?;
        if header[8..] != digest(frame.data()).to_le_bytes() {
            return None;
        }
        Some(frame)
    }

    fn write(self, root: &Path, frame: &Pixmap) -> io::Result<()> {
        let path = self.slot(root);
        let bucket = path.parent().unwrap();
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(bucket)?;
        // Serialize only publication, never FFmpeg or readers. A crashed writer
        // leaves at most one temporary file, removed by the next writer.
        let lock = File::open(bucket)?;
        lock.lock()?;
        let temp = bucket.join(".pending");
        let _ = fs::remove_file(&temp);
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)?;
        out.write_all(&self.fingerprint().to_le_bytes())?;
        out.write_all(&digest(frame.data()).to_le_bytes())?;
        out.write_all(frame.data())?;
        fs::rename(temp, &path)?;
        let mut old: Vec<_> = fs::read_dir(bucket)?
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p == path || p.extension()? != "rgba" {
                    return None;
                }
                let meta = e.metadata().ok()?;
                Some((meta.accessed().ok()?.max(meta.modified().ok()?), p))
            })
            .collect();
        old.sort_unstable_by_key(|e| std::cmp::Reverse(e.0));
        for (_, file) in old.into_iter().skip(PER_BUCKET - 1) {
            let _ = fs::remove_file(file);
        }
        Ok(())
    }

    /// Called only on listing or decoder workers, never during painting.
    pub fn cached(self) -> Option<Pixmap> {
        self.read(&directory()?)
    }

    pub fn frame(self, path: &Path) -> Option<Pixmap> {
        if let Some(frame) = self.cached() {
            return Some(frame);
        }
        let (w, h) = size();
        let frame = senin_ui::thumbnail(path, w, h)?;
        // A recorder or editor may have rewritten the file during decode.
        if Self::new(path) != Some(self) {
            return None;
        }
        if let Some(root) = directory() {
            let _ = self.write(&root, &frame);
        }
        Some(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "senin-thumbnails-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn rejects_stale_partial_and_corrupt_frames() {
        let root = Scratch::new();
        let path = root.0.join("photo.png");
        fs::write(&path, b"first").unwrap();
        let source = Source::new(&path).unwrap();
        let (w, h) = size();
        let mut frame = Pixmap::new(w, h).unwrap();
        frame.fill(tiny_skia::Color::WHITE);
        source.write(&root.0, &frame).unwrap();
        let slot = source.slot(&root.0);
        assert_eq!(
            fs::metadata(&slot).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(source.read(&root.0).unwrap().data(), frame.data());
        fs::write(&path, b"updated").unwrap();
        assert!(Source::new(&path).unwrap().read(&root.0).is_none());
        let mut bytes = fs::read(&slot).unwrap();
        bytes[30] ^= 1;
        fs::write(&slot, &bytes).unwrap();
        assert!(source.read(&root.0).is_none());
        fs::write(&slot, &bytes[..16]).unwrap();
        assert!(source.read(&root.0).is_none());
    }

    #[test]
    fn bucket_stays_bounded_and_keeps_newly_written_frame() {
        let root = Scratch::new();
        let path = root.0.join("clip.mkv");
        fs::write(&path, b"clip").unwrap();
        let mut source = Source::new(&path).unwrap();
        let (w, h) = size();
        let frame = Pixmap::new(w, h).unwrap();
        let bucket = source.slot(&root.0).parent().unwrap().to_owned();
        for _ in 0..PER_BUCKET + 2 {
            loop {
                source.inode += 1;
                if source.slot(&root.0).starts_with(&bucket) {
                    break;
                }
            }
            source.write(&root.0, &frame).unwrap();
        }
        assert_eq!(fs::read_dir(bucket).unwrap().count(), PER_BUCKET);
        assert!(source.read(&root.0).is_some());
    }
}
