pub mod clock;
pub mod login;
use super::Temporary;
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

pub fn supported(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        ["jpg", "jpeg", "png"]
            .iter()
            .any(|kind| ext.eq_ignore_ascii_case(kind))
    })
}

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
        return Err(io::Error::other("Choose a JPEG or PNG file"));
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(io::Error::other("Wallpaper exceeds 32 MiB"));
    }
    Ok(bytes)
}

pub fn png(bytes: &[u8]) -> io::Result<senin_ui::Pixmap> {
    if bytes.len() < 24 || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Invalid PNG"));
    }
    let w = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let h = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
    if w.max(h) > 8192 || w.saturating_mul(h) > 9_000_000 {
        return Err(io::Error::other("Wallpaper exceeds 9 megapixels"));
    }
    senin_ui::Pixmap::decode_png(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn decode(bytes: &[u8]) -> io::Result<((i32, i32), Vec<u8>)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.len() >= 24 {
        let pixmap = png(bytes)?;
        let (w, h) = (pixmap.width(), pixmap.height());
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for pixel in pixmap.data().chunks_exact(4) {
            rgb.extend_from_slice(&pixel[..3]);
        }
        return Ok(((w as i32, h as i32), rgb));
    }
    let mut decoder = jpeg_decoder::Decoder::new(bytes);
    decoder.set_max_decoding_buffer_size(32 * 1024 * 1024);
    decoder
        .scale(
            senin_display::MAX_WIDTH as u16,
            senin_display::MAX_HEIGHT as u16,
        )
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let rgb = decoder
        .decode()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let image = decoder
        .info()
        .filter(|info| info.pixel_format == jpeg_decoder::PixelFormat::RGB24)
        .ok_or_else(|| io::Error::other("Choose an RGB JPEG"))?;
    Ok(((image.width.into(), image.height.into()), rgb))
}

pub const DEFAULT: &str = "/usr/local/share/senin/wallpaper-session.jpg";

pub fn set(source: Option<PathBuf>) -> io::Result<&'static str> {
    let target = location().ok_or_else(|| io::Error::other("No configuration folder"))?;
    let Some(source) = source else {
        if let Err(e) = fs::remove_file(target) {
            if e.kind() != io::ErrorKind::NotFound {
                return Err(e);
            }
        }
        let _ = login::sync();
        return Ok("Default wallpaper restored");
    };
    let bytes = read(&source)?;
    let (size, rgb) = decode(&bytes)?;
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
    let _ = login::publish(&bytes, size, &rgb);
    Ok("Wallpaper changed")
}
