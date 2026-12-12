use super::Temporary;
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

pub fn location() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|p| p.join(".config")))
        .map(|p| p.join("senin/wallpaper.jpg"))
}

pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    const LIMIT: u64 = 32 * 1024 * 1024;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("Choose a JPEG file"));
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(io::Error::other("Wallpaper exceeds 32 MiB"));
    }
    Ok(bytes)
}

pub fn decode(bytes: &[u8]) -> io::Result<((i32, i32), Vec<u8>)> {
    let mut decoder = jpeg_decoder::Decoder::new(bytes);
    decoder.set_max_decoding_buffer_size(32 * 1024 * 1024);
    decoder
        .scale(
            senin_display::MAX_WIDTH as u16,
            senin_display::MAX_HEIGHT as u16,
        )
        .map_err(io::Error::other)?;
    let rgb = decoder.decode().map_err(io::Error::other)?;
    let image = decoder
        .info()
        .filter(|info| info.pixel_format == jpeg_decoder::PixelFormat::RGB24)
        .ok_or_else(|| io::Error::other("Choose an RGB JPEG"))?;
    Ok(((image.width.into(), image.height.into()), rgb))
}

pub(super) fn set(source: Option<PathBuf>) -> io::Result<&'static str> {
    let target = location().ok_or_else(|| io::Error::other("No configuration folder"))?;
    let Some(source) = source else {
        fs::remove_file(target)?;
        return Ok("Default wallpaper restored");
    };
    let bytes = read(&source)?;
    decode(&bytes)?;
    let parent = target.parent().unwrap();
    fs::create_dir_all(parent)?;
    let staging = Temporary::create(parent)?;
    let copy = staging.0.join("wallpaper");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&copy)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    fs::rename(copy, target)?;
    Ok("Wallpaper changed")
}
