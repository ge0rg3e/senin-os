use crate::{catalog::valid_id, photo::Photo};
use flate2::read::GzDecoder;
use std::{
    collections::HashMap,
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub type Icons = HashMap<String, Vec<u8>>;
const SERVER: &str = "https://screenshots.debian.net";
const MB: u64 = 1024 * 1024;

fn cache() -> Option<PathBuf> {
    env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".cache")))
        .map(|p| p.join("senin/software"))
}

fn save(path: &Path, data: &[u8]) -> std::io::Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut f = fs::File::create_new(&tmp)?;
    let result = f.write_all(data).and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

// Validate both cached and downloaded bytes before publishing a cache entry.
fn asset<T>(name: &str, url: &str, limit: u64, decode: impl Fn(&[u8]) -> Option<T>) -> Option<T> {
    let path = cache().map(|dir| dir.join(name));
    let bundled = Path::new("/usr/local/share/senin/software").join(name);
    let mut stale = None;
    for file in path.iter().chain([&bundled]) {
        let Ok(meta) = file.metadata() else { continue };
        if !meta.is_file() || meta.len() > limit {
            continue;
        }
        let Some(value) = fs::read(file).ok().and_then(|data| decode(&data)) else {
            continue;
        };
        if name.ends_with(".img")
            || meta
                .modified()
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age.as_secs() < 7 * 86400)
        {
            return Some(value);
        }
        stale = Some(value);
        break;
    }
    let download = || {
        let mut child = Command::new("/usr/bin/curl")
            .args([
                "-q",
                "-fs",
                "--proto",
                "=https",
                "--connect-timeout",
                "5",
                "--max-time",
                if limit > 5 * MB { "60" } else { "12" },
                "--max-filesize",
                &limit.to_string(),
                url,
            ])
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        let mut data = Vec::new();
        let read = child.stdout.take()?.take(limit + 1).read_to_end(&mut data);
        if !child.wait().ok()?.success() || read.is_err() || data.len() as u64 > limit {
            return None;
        }
        let value = decode(&data)?;
        if let Some(path) = path {
            let _ = save(&path, &data);
        }
        Some(value)
    };
    download().or(stale)
}

pub fn icons() -> Icons {
    let mut icons = asset(
        "trixie-icons.tar.gz",
        "https://deb.debian.org/debian/dists/trixie/main/dep11/icons-64x64.tar.gz",
        16 * MB,
        parse_icons,
    )
    .unwrap_or_default();
    // Third-party repositories are absent from Debian's DEP-11 archive.
    for &(id, _, _) in crate::catalog::PICKS {
        if icons.contains_key(id) {
            continue;
        }
        let path = format!("/usr/share/icons/hicolor/64x64/apps/{id}.png");
        if let Ok(data) = fs::read(path) {
            if data.len() <= 128 * 1024 && crate::photo::png_size(&data, 128) {
                icons.insert(id.into(), data);
            }
        }
    }
    icons
}

// DEP-11 stores package_icon.png in regular tar entries. Never unpack paths.
fn parse_icons(bytes: &[u8]) -> Option<Icons> {
    let mut tar = Vec::new();
    GzDecoder::new(bytes)
        .take(32 * MB + 1)
        .read_to_end(&mut tar)
        .ok()?;
    if tar.len() as u64 > 32 * MB {
        return None;
    }
    let mut rest = tar.as_slice();
    let mut icons = Icons::new();
    loop {
        let header = rest.get(..512)?;
        if header.iter().all(|b| *b == 0) {
            return (!icons.is_empty()).then_some(icons);
        }
        let size = usize::from_str_radix(
            std::str::from_utf8(&header[124..136])
                .ok()?
                .trim_matches(['\0', ' ']),
            8,
        )
        .ok()?;
        let body = rest.get(512..)?.get(..size)?;
        rest = rest.get(512 + size.next_multiple_of(512)..)?;
        if !matches!(header[156], 0 | b'0')
            || body.len() > 128 * 1024
            || !crate::photo::png_size(body, 128)
        {
            continue;
        }
        let Ok(name) = std::str::from_utf8(&header[..100]) else {
            continue;
        };
        if let Some((id, _)) = name.split_once('_').filter(|(id, _)| valid_id(id)) {
            icons.entry(id.into()).or_insert_with(|| body.to_vec());
        }
    }
}

fn indices(id: &str, data: &[u8]) -> Option<Vec<u64>> {
    let json: serde_json::Value = serde_json::from_slice(data).ok()?;
    let prefix = format!("{SERVER}/screenshot/{id}/");
    Some(
        json["screenshots"]
            .as_array()?
            .iter()
            .filter_map(|s| {
                s["screenshot_image_url"]
                    .as_str()?
                    .strip_prefix(&prefix)?
                    .parse()
                    .ok()
            })
            .take(3)
            .collect(),
    )
}

pub fn photos(id: &str, mut current: impl FnMut() -> bool) -> Vec<Photo> {
    if !valid_id(id) {
        return vec![];
    }
    let ids = asset(
        &format!("{id}.json"),
        &format!("{SERVER}/json/package/{id}"),
        256 * 1024,
        |b| indices(id, b),
    )
    .unwrap_or_default();
    ids.into_iter()
        .take_while(|_| current())
        .filter_map(|n| {
            asset(
                &format!("{id}-{n}.img"),
                &format!("{SERVER}/screenshot/{id}/{n}"),
                5 * MB,
                Photo::remote,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_image_sources() {
        let data=br#"{"screenshots":[{"screenshot_image_url":"https://screenshots.debian.net/screenshot/vlc/12"},{"screenshot_image_url":"https://example.com/1"},{"screenshot_image_url":"https://screenshots.debian.net/screenshot/vlc/../3"}]}"#;
        assert_eq!(indices("vlc", data), Some(vec![12]));
        assert_eq!(indices("other", data), Some(vec![]));
        assert!(parse_icons(b"bad").is_none());
        assert!(Photo::remote(b"bad").is_none());
    }
}
