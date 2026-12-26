use super::*;
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::process::Stdio;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn baseline(name: &str) -> Result<&str> {
    let Some((stable, id)) = name.split_once("+local.") else {
        return Ok(name);
    };
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err("invalid local desktop version".into());
    }
    Ok(stable)
}

pub(super) fn build() -> Result<()> {
    if fs::metadata("/proc/self")?.uid() == 0 {
        return Err("run senin-update local as your regular user without sudo".into());
    }
    if !Path::new("crates/senin-compositor/Cargo.toml").is_file() {
        return Err("run senin-update local from the Senin checkout root".into());
    }
    run(Command::new("cargo").args([
        "build",
        "--workspace",
        "--locked",
        "--release",
        "--target-dir",
        "target",
        "--target",
        "x86_64-unknown-linux-gnu",
    ]))?;
    let source = Path::new("target/x86_64-unknown-linux-gnu/release");
    validate(source)?;
    let mut child = Command::new("/usr/bin/sudo")
        .args(["-A", "/usr/local/bin/senin-update", "--apply-local"])
        .stdin(Stdio::piped())
        .spawn()?;
    let result = send(source, child.stdin.take().unwrap());
    if !child.wait()?.success() {
        return Err("local installation failed".into());
    }
    result
}

// Read checkout files as the developer. Only the installed updater runs as root.
pub(super) fn send(source: &Path, mut stream: impl Write) -> Result<()> {
    for app in APPS {
        if *app == "senin-update" {
            continue;
        }
        let mut file = File::open(source.join(app))?;
        let size = file.metadata()?.len();
        stream.write_all(&size.to_le_bytes())?;
        if io::copy(&mut file, &mut stream)? != size {
            return Err("build changed during installation".into());
        }
    }
    Ok(())
}

pub(super) fn install(base: &Path, work: &Path, mut stream: impl Read) -> Result<()> {
    let directory = File::open(base)?;
    directory
        .try_lock()
        .map_err(|_| "another desktop update is running")?;
    let current = installed(base, "current")?;
    let stable = baseline(&current)?;
    let id = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let next = format!("{stable}+local.{id}");
    let staging = work.join("staging");
    fs::create_dir(&staging)?;
    fs::set_permissions(&staging, fs::Permissions::from_mode(0o755))?;
    for app in APPS {
        // Keep recovery independent of code from the development checkout.
        let path = staging.join(app);
        if *app == "senin-update" {
            fs::hard_link(base.join(stable).join(app), path)?;
            continue;
        }
        let mut length = [0; 8];
        stream.read_exact(&mut length)?;
        let size = u64::from_le_bytes(length);
        if !(64..=256 * 1024 * 1024).contains(&size) {
            return Err(format!("invalid size for {app}").into());
        }
        let mut binary = stream.by_ref().take(size);
        let mut header = [0; 20];
        binary.read_exact(&mut header)?;
        if !header.starts_with(b"\x7fELF\x02\x01") || header[18..] != [62, 0] {
            return Err(format!("expected an amd64 ELF binary for {app}").into());
        }
        let mut output = File::create_new(path)?;
        output.write_all(&header)?;
        io::copy(&mut binary, &mut output)?;
        if binary.limit() != 0 {
            return Err(format!("incomplete binary for {app}").into());
        }
        output.set_permissions(fs::Permissions::from_mode(0o755))?;
        output.sync_all()?;
    }
    File::open(&staging)?.sync_all()?;
    fs::rename(staging, base.join(&next))?;
    activate(base, &current, &next, false)
}
