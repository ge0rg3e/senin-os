use super::{run, Action, Result, Row};
use std::{collections::BTreeSet, env, fs, path::PathBuf};

pub(crate) const TYPES: [(&str, &[&str]); 3] = [
    (
        "Web Browser",
        &[
            "x-scheme-handler/https",
            "x-scheme-handler/http",
            "text/html",
        ],
    ),
    ("Email", &["x-scheme-handler/mailto"]),
    ("PDF Documents", &["application/pdf"]),
];

fn display_name(id: &str) -> String {
    let home = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    let dirs = env::var_os("XDG_DATA_DIRS")
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    for base in home.into_iter().chain(env::split_paths(&dirs)) {
        let file = base.join("applications").join(id);
        if !file
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= 1024 * 1024)
        {
            continue;
        }
        let Ok(text) = fs::read_to_string(file) else {
            continue;
        };
        let mut entry = false;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                entry = line == "[Desktop Entry]";
            } else if entry {
                if let Some(name) = line.strip_prefix("Name=").filter(|name| !name.is_empty()) {
                    return name.into();
                }
            }
        }
    }
    id.trim_end_matches(".desktop").into()
}

pub(crate) fn handlers(kind: usize, output: &str) -> Vec<Row> {
    let mut seen = BTreeSet::new();
    let mut rows = Vec::new();
    for line in output.lines() {
        let default = line.starts_with("Default application for ");
        let id = if default {
            line.rsplit_once(": ").map_or("", |(_, app)| app)
        } else {
            line.trim()
        };
        if !id.ends_with(".desktop")
            || id.starts_with('-')
            || id.contains('/')
            || id.chars().any(char::is_control)
            || !seen.insert(id)
        {
            continue;
        }
        rows.push(Row {
            title: TYPES[kind].0.into(),
            detail: display_name(id),
            button: if default { "Default" } else { "Use" },
            action: Action::Handler(kind, id.into()),
        });
    }
    rows
}

pub(super) fn list() -> Result<Vec<Row>> {
    let mut rows = Vec::new();
    for (i, (_, types)) in TYPES.iter().enumerate() {
        let output = run("/usr/bin/gio", &["mime", types[0]])?;
        rows.extend(handlers(i, &output));
    }
    Ok(rows)
}

pub(super) fn apply(kind: usize, id: &str) -> Result<String> {
    for mime in TYPES[kind].1 {
        run("/usr/bin/gio", &["mime", mime, id])?;
    }
    Ok("Default application saved".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn isolated_associations() {
        // Re-enter only this test in an isolated XDG home so the worker can
        // exercise the real GIO tool without changing the developer's defaults.
        use std::{env, fs, process::Command};
        if !std::path::Path::new("/usr/bin/gio").exists() {
            return;
        }
        if env::var_os("SENIN_DEFAULTS_CHILD").is_some() {
            assert!(super::list()
                .unwrap()
                .iter()
                .any(|r| r.detail == "Senin Test"));
            super::apply(0, "senin-test.desktop").unwrap();
            let saved = fs::read_to_string(
                std::path::PathBuf::from(env::var_os("XDG_CONFIG_HOME").unwrap())
                    .join("mimeapps.list"),
            )
            .unwrap();
            for ty in super::TYPES[0].1 {
                assert!(saved.contains(&format!("{ty}=senin-test.desktop")));
            }
            return;
        }
        let root = env::temp_dir().join(format!("senin-associations-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let data = root.join("applications");
        fs::create_dir(&data).unwrap();
        fs::write(data.join("senin-test.desktop"),"[Desktop Entry]\nType=Application\nName=Senin Test\nExec=/bin/true %u\nMimeType=x-scheme-handler/https;\n").unwrap();
        fs::write(
            data.join("mimeinfo.cache"),
            "[MIME Cache]\nx-scheme-handler/https=senin-test.desktop;\n",
        )
        .unwrap();
        let result = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "services::defaults::tests::isolated_associations",
            ])
            .env("SENIN_DEFAULTS_CHILD", "1")
            .env("HOME", &root)
            .env("XDG_CONFIG_HOME", &root)
            .env("XDG_DATA_HOME", &root)
            .status();
        fs::remove_dir_all(&root).unwrap();
        assert!(result.unwrap().success());
    }

    #[test]
    fn current_handler_appears_once() {
        let rows=super::handlers(0,"Default application for x-scheme-handler/https: first.desktop\nRegistered applications:\n  first.desktop\n  second.desktop\nRecommended applications:\n  second.desktop\n  -invalid.desktop");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].button, "Default");
        assert_eq!(rows[1].detail, "second");
    }
}
