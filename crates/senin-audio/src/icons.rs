use std::{env, fs, path::PathBuf, sync::Arc};
use tiny_skia::Pixmap;

fn candidates(name: &str, hint: &str) -> Vec<String> {
    let mut ids = Vec::new();
    match name.to_ascii_lowercase().as_str() {
        "brave" | "brave web browser" => {
            ids.extend(["brave-browser".into(), "brave-origin".into()])
        }
        "firefox" => ids.push("firefox-esr".into()),
        "google chrome" => ids.push("google-chrome".into()),
        "discord" | "discord-phoenix" => ids.push("discord".into()),
        _ => {}
    }
    ids.push(hint.to_owned());
    ids.push(name.to_lowercase().replace(' ', "-"));
    ids.retain(|id| {
        !id.is_empty()
            && id.len() <= 150
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    });
    ids
}

// Only look up themed icon names. A stream cannot request arbitrary file paths.
pub(super) fn load(name: &str, hint: &str) -> Option<Arc<Pixmap>> {
    let home = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    let dirs = env::var_os("XDG_DATA_DIRS")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let roots: Vec<_> = home
        .into_iter()
        .chain(env::split_paths(&dirs))
        .filter(|p| p.is_absolute())
        .collect();
    for id in candidates(name, hint) {
        let file = format!("{}.png", id.trim_end_matches(".png"));
        for root in &roots {
            for path in [48, 32, 64, 24, 96, 128, 256, 512, 16]
                .map(|s| root.join(format!("icons/hicolor/{s}x{s}/apps/{file}")))
                .into_iter()
                .chain([root.join("pixmaps").join(&file)])
            {
                if !path
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.len() <= 4 * 1024 * 1024)
                {
                    continue;
                }
                if let Some(pixmap) = fs::read(path)
                    .ok()
                    .and_then(|data| Pixmap::decode_png(&data).ok())
                {
                    return Some(Arc::new(pixmap));
                }
            }
        }
    }
    None
}

#[test]
fn desktop_aliases_and_untrusted_stream_names() {
    assert_eq!(candidates("Brave", "brave")[0], "brave-browser");
    assert!(candidates("../x", "/tmp/x").is_empty());
}
