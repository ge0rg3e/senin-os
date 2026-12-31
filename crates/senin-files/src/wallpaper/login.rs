//! Public sign-in appearance. The session hook provisions regular files in a
//! root-owned directory. Never pass a home path or encoded photo to the greeter.
use super::{
    clock::{Options, Photo},
    DEFAULT,
};
use rustix::fs::{flock, FlockOperation};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

const STATE: &str = "/var/lib/senin-wayland";
const MAGIC: &[u8; 4] = b"SWA1";

fn uid() -> u32 {
    // SAFETY: getuid takes no arguments and cannot fail.
    unsafe { libc::getuid() }
}

fn open(dir: &Path, user: u32, kind: &str, write: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(!write)
        .write(write)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(format!("login-{user}.{kind}")))?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != user || meta.nlink() != 1 {
        return Err(io::Error::other("Invalid sign-in file"));
    }
    flock(
        &file,
        if write {
            FlockOperation::NonBlockingLockExclusive
        } else {
            FlockOperation::NonBlockingLockShared
        },
    )?;
    if write {
        file.set_len(0)?;
    }
    Ok(file)
}

pub(super) fn clock(text: &str) -> io::Result<()> {
    open(Path::new(STATE), uid(), "clock", true)?.write_all(text.as_bytes())
}

fn write_photo(
    dir: &Path,
    user: u32,
    bytes: &[u8],
    size: (i32, i32),
    rgb: &[u8],
) -> io::Result<()> {
    let mut file = open(dir, user, "rgb", true)?;
    let profile = match Photo::identify(bytes) {
        Some(Photo::Fuji) => 1,
        Some(Photo::Lavaredo) => 2,
        Some(Photo::Monument) => 3,
        _ => 0,
    };
    file.write_all(MAGIC)?;
    file.write_all(&size.0.to_le_bytes())?;
    file.write_all(&size.1.to_le_bytes())?;
    file.write_all(&[profile])?;
    file.write_all(rgb)
}

pub(super) fn publish(bytes: &[u8], size: (i32, i32), rgb: &[u8]) -> io::Result<()> {
    write_photo(Path::new(STATE), uid(), bytes, size, rgb)
}

pub fn sync() -> io::Result<()> {
    clock(&Options::load().encode())?;
    let path = super::location()
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(DEFAULT));
    let bytes = super::read(&path)?;
    let (size, rgb) = super::decode(&bytes)?;
    publish(&bytes, size, &rgb)
}

pub struct Appearance {
    pub size: (i32, i32),
    pub rgb: Vec<u8>,
    pub photo: Photo,
    pub options: Options,
}

pub fn load(user: u32) -> Option<Appearance> {
    read(Path::new(STATE), user).ok()
}

fn read(dir: &Path, user: u32) -> io::Result<Appearance> {
    let mut file = open(dir, user, "rgb", false)?;
    let mut header = [0; 13];
    file.read_exact(&mut header)?;
    let w = i32::from_le_bytes(header[4..8].try_into().unwrap());
    let h = i32::from_le_bytes(header[8..12].try_into().unwrap());
    if &header[..4] != MAGIC
        || !(1..=8192).contains(&w)
        || !(1..=8192).contains(&h)
        || w * h > 11_184_810
    {
        return Err(io::Error::other("Invalid sign-in image"));
    }
    let size = (w, h);
    let len = (w * h * 3) as usize;
    if file.metadata()?.len() != header.len() as u64 + len as u64 {
        return Err(io::Error::other("Incomplete sign-in image"));
    }
    let mut rgb = vec![0; len];
    file.read_exact(&mut rgb)?;
    let trace = match header[12] {
        1 => Some(Photo::Fuji),
        2 => Some(Photo::Lavaredo),
        3 => Some(Photo::Monument),
        _ => None,
    };
    let photo =
        Photo::from_pixels(trace, size, &rgb).ok_or_else(|| io::Error::other("Invalid image"))?;
    let mut text = String::new();
    open(dir, user, "clock", false)?
        .take(4096)
        .read_to_string(&mut text)?;
    Ok(Appearance {
        size,
        rgb,
        photo,
        options: Options::parse(&text),
    })
}

#[test]
fn round_trip_is_per_user_bounded_and_excludes_metadata() {
    let dir = crate::Temporary::create(&std::env::temp_dir()).unwrap();
    let user = uid();
    let image = dir.0.join(format!("login-{user}.rgb"));
    let config = dir.0.join(format!("login-{user}.clock"));
    let o = Options {
        show: 2,
        x: 12,
        ..Options::glass()
    };
    std::fs::write(&config, o.encode()).unwrap();
    std::fs::write(&image, []).unwrap();
    let pixels = [1, 2, 3, 4, 5, 6];
    write_photo(&dir.0, user, b"private metadata", (2, 1), &pixels).unwrap();
    let a = read(&dir.0, user).unwrap();
    assert_eq!(a.options, o);
    assert_eq!(a.rgb, pixels);
    assert!(read(&dir.0, user + 1).is_err());
    let mut invalid = std::fs::read(&image).unwrap();
    assert_eq!(invalid.len(), 13 + pixels.len());
    invalid[4..8].copy_from_slice(&i32::MAX.to_le_bytes());
    std::fs::write(&image, invalid).unwrap();
    assert!(read(&dir.0, user).is_err());
    std::fs::remove_file(&image).unwrap();
    std::os::unix::fs::symlink(&config, &image).unwrap();
    assert!(open(&dir.0, user, "rgb", true).is_err());
}
