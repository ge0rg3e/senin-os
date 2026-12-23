// One keyd configuration per supported keyboard model. The desktop process
// only reads configs. The authenticated helper owns writes and reloads.
use anyhow::{bail, ensure, Context, Result};
use std::{
    fs,
    io::{ErrorKind, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

const DIR: &str = "/etc/keyd";
const MARKER: &str = "# Managed by OpenPeripherals";
pub fn executable() -> Option<&'static str> {
    [
        "/usr/bin/keyd.rvaiya",
        "/usr/bin/keyd",
        "/usr/local/bin/keyd",
    ]
    .into_iter()
    .find(|p| Path::new(p).is_file())
}
fn path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("openperipherals-{}.conf", id.replace(':', "-")))
}
fn name(key: &str) -> &str {
    match key {
        "leftctrl" => "leftcontrol",
        "rightctrl" => "rightcontrol",
        _ => key,
    }
}
fn ui_name(key: &str) -> &str {
    match key {
        "leftcontrol" => "leftctrl",
        "rightcontrol" => "rightctrl",
        _ => key,
    }
}
fn encode(id: &str, keys: &[String]) -> Result<String> {
    let mut conf = format!("{MARKER}\n[ids]\nk:{id}\n\n[main]\n");
    for key in keys {
        ensure!(
            ROWS.iter()
                .flat_map(|group| group.iter())
                .flat_map(|row| row.split_whitespace())
                .any(|k| k == key),
            "Invalid key: {key}"
        );
        conf.push_str(&format!("{} = noop\n", name(key)));
    }
    Ok(conf)
}
fn decode(id: &str, conf: &str) -> Result<Vec<String>> {
    let owned = conf.starts_with(MARKER);
    let normalize = |s: String| {
        if owned {
            s
        } else {
            s.lines()
                .skip(1)
                .map(|line| format!("{line}\n"))
                .collect::<String>()
        }
    };
    let header = normalize(encode(id, &[])?);
    let body = conf
        .strip_prefix(&header)
        .context("Existing keyd file is not managed by OpenPeripherals")?;
    let mut keys = vec![];
    for line in body.lines() {
        let key = line
            .strip_suffix(" = noop")
            .context("Unexpected mapping in keyd file")?;
        keys.push(ui_name(key).to_owned());
    }
    ensure!(
        normalize(encode(id, &keys)?) == conf,
        "Config was modified outside OpenPeripherals"
    );
    Ok(keys)
}
fn original(file: &Path) -> Result<Option<String>> {
    match fs::symlink_metadata(file) {
        Ok(metadata) => {
            ensure!(metadata.is_file(), "Expected a regular config file");
            Ok(Some(fs::read_to_string(file)?))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
// Accept existing single-model noop lists only when they round-trip byte for byte.
// Other user mappings, comments and wildcard configs must remain untouched.
fn locate(dir: &Path, id: &str) -> Result<PathBuf> {
    let managed = path(dir, id);
    if !dir.exists() {
        return Ok(managed);
    }
    let mut found = None;
    for entry in fs::read_dir(dir)? {
        let file = entry?.path();
        if file.extension().is_none_or(|e| e != "conf") {
            continue;
        }
        let Some(text) = original(&file)? else {
            continue;
        };
        if file == managed || conflicts(&text, id) {
            ensure!(
                found.is_none(),
                "Multiple keyd profiles match this keyboard"
            );
            decode(id, &text)?;
            found = Some(file);
        }
    }
    Ok(found.unwrap_or(managed))
}
pub fn read(id: &str) -> Result<Vec<String>> {
    let file = locate(Path::new(DIR), id)?;
    original(&file)?
        .map(|s| decode(id, &s))
        .transpose()
        .map(Option::unwrap_or_default)
}
fn replace(file: &Path, data: Option<&str>) -> Result<()> {
    if let Some(data) = data {
        let tmp = file.with_extension(format!("tmp-{}", std::process::id()));
        let mut output = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&tmp)?;
        let result = (|| -> Result<()> {
            output.write_all(data.as_bytes())?;
            output.set_permissions(fs::Permissions::from_mode(0o644))?;
            output.sync_all()?;
            fs::rename(&tmp, file)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    } else {
        if file.exists() {
            fs::remove_file(file)?
        }
        Ok(())
    }
}
fn conflicts(conf: &str, id: &str) -> bool {
    let mut ids = false;
    let mut wildcard = false;
    let mut excluded = false;
    for line in conf.lines() {
        let value = line
            .split('#')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if value.starts_with('[') {
            ids = value == "[ids]";
            continue;
        }
        if !ids {
            continue;
        }
        let value = value.strip_prefix("k:").unwrap_or(&value);
        wildcard |= value == "*";
        excluded |= value.strip_prefix('-') == Some(id);
        if value == id
            || value
                .strip_prefix(id)
                .is_some_and(|tail| tail.starts_with(':'))
        {
            return true;
        }
    }
    wildcard && !excluded
}
fn commit(dir: &Path, id: &str, keys: &[String], reload: impl Fn() -> Result<()>) -> Result<()> {
    let file = locate(dir, id)?;
    let old = original(&file)?;
    if let Some(s) = old.as_ref() {
        decode(id, s)?;
    }
    let new = if keys.is_empty() {
        None
    } else {
        Some(encode(id, keys)?)
    };
    if new.is_some() {
        for entry in fs::read_dir(dir)? {
            let p = entry?.path();
            if p != file && p.extension().is_some_and(|e| e == "conf") {
                ensure!(
                    !conflicts(&fs::read_to_string(&p)?, id),
                    "Keyboard already configured in {}",
                    p.display()
                );
            }
        }
    }
    if old == new {
        return Ok(());
    }
    if let Some(text) = old.as_ref().filter(|s| !s.starts_with(MARKER)) {
        let backup = file.with_extension("conf.senin-backup");
        if !backup.exists() {
            replace(&backup, Some(text))?
        }
        ensure!(
            original(&backup)?.as_ref() == Some(text),
            "Existing backup differs"
        );
    }
    replace(&file, new.as_deref())?;
    if let Err(e) = reload() {
        replace(&file, old.as_deref()).context("Failed to restore keyd configuration")?;
        reload().context("Config restored but keyd recovery failed")?;
        return Err(e.context("Restored previous keyd configuration"));
    }
    Ok(())
}

pub fn install(id: &str, keys: &[String]) -> Result<()> {
    ensure!(
        unsafe { libc::geteuid() } == 0,
        "Administrator authorization required"
    );
    ensure!(
        super::hid::scan()
            .iter()
            .any(|d| d.keyboard_id().as_deref() == Some(id)),
        "Keyboard must be connected"
    );
    let keyd = executable().context("Install keyd first")?;
    let mut keys = keys.to_vec();
    keys.sort();
    keys.dedup();
    let valid = Command::new(keyd).arg("list-keys").output()?;
    ensure!(valid.status.success(), "keyd list-keys failed");
    let supported = std::str::from_utf8(&valid.stdout)?;
    for k in &keys {
        ensure!(
            supported.lines().any(|v| v == name(k)),
            "Unsupported key: {k}"
        )
    }
    let dir = Path::new(DIR);
    fs::create_dir_all(dir)?;
    let lock = fs::File::open(dir)?;
    lock.try_lock().context("Another keyd update is running")?;
    // A held key can make keyd 2.5 spin indefinitely in device_grab.
    // Bound the client wait and restart the daemon with the restored
    // config if it cannot service the rollback either.
    let timed_out = std::cell::Cell::new(false);
    commit(dir, id, &keys, || {
        if timed_out.get() {
            let status = Command::new("/usr/bin/timeout")
                .args([
                    "5",
                    "/usr/bin/systemctl",
                    "--no-block",
                    "restart",
                    "keyd.service",
                ])
                .status()?;
            ensure!(status.success(), "Cannot restart keyd.service");
            return Ok(());
        }
        let result = Command::new("/usr/bin/timeout")
            .args(["-k", "1", "6", keyd, "reload"])
            .output()?;
        if matches!(result.status.code(), Some(124 | 137)) {
            timed_out.set(true);
            bail!("keyd timed out. Release all keys or reconnect the keyboard, then retry.");
        }
        ensure!(
            result.status.success(),
            "keyd reload failed. Check keyd.service. {}",
            String::from_utf8_lossy(&result.stderr)
        );
        Ok(())
    })
}
pub fn save(id: &str, keys: &[String]) -> Result<()> {
    ensure!(
        executable().is_some(),
        "Install keyd and enable keyd.service first"
    );
    let settings = std::env::current_exe()?;
    let status = Command::new(settings.with_file_name("senin-terminal"))
        .args(["--exec", "/usr/bin/sudo", "--"])
        .arg(settings)
        .args(["--save-keyd", id])
        .args(keys)
        .status()?;
    let mut saved = read(id)?;
    saved.sort();
    let mut expected = keys.to_vec();
    expected.sort();
    ensure!(
        status.success() && saved == expected,
        "Keyboard changes were not saved"
    );
    Ok(())
}
pub const ROWS: [&[&str]; 4] = [
    &[
        "esc f1 f2 f3 f4 f5 f6 f7 f8 f9 f10 f11 f12",
        "grave 1 2 3 4 5 6 7 8 9 0 minus equal backspace",
        "tab q w e r t y u i o p leftbrace rightbrace backslash",
        "capslock a s d f g h j k l semicolon apostrophe enter",
        "leftshift z x c v b n m comma dot slash rightshift",
        "leftctrl leftmeta leftalt space rightalt rightmeta compose rightctrl",
    ],
    &[
        "sysrq scrolllock pause",
        "insert home pageup",
        "delete end pagedown",
        "left up down right",
    ],
    &[
        "numlock kpslash kpasterisk kpminus",
        "kp7 kp8 kp9 kpplus",
        "kp4 kp5 kp6",
        "kp1 kp2 kp3 kpenter",
        "kp0 kpdot",
    ],
    &[
        "previoussong playpause nextsong stopcd",
        "mute volumedown volumeup",
    ],
];

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "1532:0226";

    #[test]
    fn keyboard_mappings() -> Result<()> {
        let keys: Vec<String> = ROWS
            .into_iter()
            .flatten()
            .flat_map(|r| r.split_whitespace())
            .map(String::from)
            .collect();
        let data = encode(ID, &keys)?;
        assert!(data.contains("k:1532:0226\n"));
        assert!(data.contains("leftcontrol = noop\n"));
        assert!(data.contains("playpause = noop\n"));
        assert_eq!(decode(ID, &data)?, keys);
        assert!(encode(ID, &["mute\n[main]".into()]).is_err());
        if let Some(bin) = executable() {
            let result = Command::new(bin).arg("list-keys").output()?;
            let names = std::str::from_utf8(&result.stdout)?;
            for key in keys {
                assert!(names.lines().any(|s| s == name(&key)), "{key}");
            }
        }
        Ok(())
    }

    #[test]
    fn plain_profile_preserves_backup() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let file = tmp.path().join("keyboard.conf");
        let text = "[ids]\nk:1532:0226\n\n[main]\nmute = noop\n";
        fs::write(&file, text)?;
        assert_eq!(locate(tmp.path(), ID)?, file);
        commit(tmp.path(), ID, &["volumedown".into()], || Ok(()))?;
        assert_eq!(
            fs::read_to_string(file.with_extension("conf.senin-backup"))?,
            text
        );
        Ok(())
    }
    #[test]
    fn save_rollback_and_restore() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let file = path(tmp.path(), ID);
        let keys = ["mute".into(), "volumeup".into()];
        commit(tmp.path(), ID, &keys, || Ok(()))?;
        assert!(commit(tmp.path(), ID, &[], || bail!("offline")).is_err());
        assert_eq!(decode(ID, &fs::read_to_string(&file)?)?, keys);
        commit(tmp.path(), ID, &[], || Ok(()))?;
        assert!(!file.exists());
        Ok(())
    }

    #[test]
    fn protect_user_configs() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let file = path(tmp.path(), ID);
        assert!(!conflicts("[ids]\n*\n-1532:0226", ID));
        assert!(conflicts("[ids]\nk:1532:0226", ID));
        fs::write(tmp.path().join("default.conf"), "[ids]\n*")?;
        assert!(commit(tmp.path(), ID, &["mute".into()], || Ok(())).is_err());
        assert!(!file.exists());
        fs::write(&file, "custom")?;
        assert!(commit(tmp.path(), ID, &[], || Ok(())).is_err());
        assert_eq!(fs::read_to_string(file)?, "custom");
        Ok(())
    }
}
