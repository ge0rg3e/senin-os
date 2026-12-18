use std::error::Error;
use std::fs::{self, File};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;
use std::process::Command;

mod local;
#[cfg(test)]
mod tests;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const RELEASES: &str = "https://github.com/ge0rg3e/senin-os/releases";
const PACKAGE: &str = "senin-desktop-amd64.tar.gz";
const APPS: &[&str] = &[
    "senin-compositor",
    "senin-files",
    "senin-terminal",
    "senin-editor",
    "senin-media",
    "senin-settings",
    "senin-task-manager",
    "senin-software",
    "senin-update",
];

fn version(value: &str) -> Result<[u32; 3]> {
    let mut parts = value.split('.');
    let mut numbers = [0; 3];
    for number in &mut numbers {
        let part = parts.next().ok_or("missing version component")?;
        if part.len() > 9
            || !part.bytes().all(|b| b.is_ascii_digit())
            || (part.len() > 1 && part.starts_with('0'))
        {
            return Err("invalid desktop version".into());
        }
        *number = part.parse()?;
    }
    if parts.next().is_some() {
        return Err("invalid desktop version".into());
    }
    Ok(numbers)
}

fn run(command: &mut Command) -> Result<()> {
    let status = command.status()?;
    if !status.success() {
        return Err(format!("{:?} failed ({status})", command.get_program()).into());
    }
    Ok(())
}

fn download(asset: &str, path: &Path) -> Result<()> {
    let limit = if asset.ends_with(PACKAGE) {
        "256M"
    } else {
        "4096"
    };
    run(Command::new("/usr/bin/curl")
        .args([
            "-q",
            "-fsSL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "15",
            "--max-time",
            "300",
            "--max-filesize",
            limit,
            "-o",
        ])
        .arg(path)
        .arg(format!("{RELEASES}/{asset}")))
}

fn installed(base: &Path, link: &str) -> Result<String> {
    let target = fs::read_link(base.join(link))?;
    let name = target.to_str().ok_or("invalid desktop link")?;
    version(local::baseline(name)?)?;
    Ok(name.to_owned())
}

fn validate(directory: &Path) -> Result<()> {
    validate_apps(directory, false)
}

fn validate_apps(directory: &Path, allow_legacy: bool) -> Result<()> {
    for app in APPS {
        let file = match directory.join(app).symlink_metadata() {
            Err(e)
                if allow_legacy
                    && matches!(*app, "senin-task-manager" | "senin-software")
                    && e.kind() == std::io::ErrorKind::NotFound =>
            {
                continue
            }
            result => result?,
        };
        if !file.is_file() || file.len() == 0 || file.permissions().mode() & 0o111 != 0o111 {
            return Err(format!("invalid executable {app}").into());
        }
    }
    Ok(())
}

fn activate(base: &Path, current: &str, next: &str, allow_legacy: bool) -> Result<()> {
    validate_apps(&base.join(next), allow_legacy)?;
    for (link, target) in [("previous", current), ("current", next)] {
        let temp = base.join(".link");
        if temp.is_symlink() {
            fs::remove_file(&temp)?;
        }
        symlink(target, &temp)?;
        fs::rename(temp, base.join(link))?;
    }
    File::open(base)?.sync_all()?;
    println!("Desktop {next} activated. Sign out and back in to start it.");
    Ok(())
}

fn update(
    base: &Path,
    work: &Path,
    action: &str,
    fetch: impl Fn(&str, &Path) -> Result<()>,
) -> Result<()> {
    let directory = File::open(base)?;
    directory
        .try_lock()
        .map_err(|_| "another desktop update is running")?;
    let current = installed(base, "current")?;
    println!("Installed desktop {current}");
    if action == "restore" {
        let stable = local::baseline(&current)?;
        if stable == current {
            return Ok(());
        }
        return activate(base, &current, stable, true);
    }
    if action == "rollback" {
        let previous = installed(base, "previous").map_err(|_| "no previous desktop available")?;
        return activate(base, &current, &previous, true);
    }
    let key = base.join("public.pem");
    if !key.is_file() {
        return Err("missing Senin update public key (public.pem)".into());
    }
    let manifest = work.join("desktop.txt");
    let signature = work.join("desktop.sig");
    fetch("latest/download/desktop.txt", &manifest)?;
    fetch("latest/download/desktop.sig", &signature)?;
    run(Command::new("/usr/bin/openssl")
        .args(["pkeyutl", "-verify", "-rawin", "-pubin", "-inkey"])
        .arg(key)
        .arg("-sigfile")
        .arg(signature)
        .arg("-in")
        .arg(&manifest))?;
    let data = fs::read_to_string(manifest)?;
    let fields = data.split_whitespace().collect::<Vec<_>>();
    let [next, digest, PACKAGE] = fields[..] else {
        return Err("invalid desktop manifest".into());
    };
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid SHA-256 digest".into());
    }
    if version(next)? <= version(local::baseline(&current)?)? {
        println!("No newer desktop available.");
        return Ok(());
    }
    println!("Available desktop {next}");
    if action == "check" {
        return Ok(());
    }
    let archive = work.join(PACKAGE);
    fetch(&format!("download/v{next}/{PACKAGE}"), &archive)?;
    let hash = Command::new("/usr/bin/sha256sum").arg(&archive).output()?;
    if !hash.status.success() || !hash.stdout.starts_with(digest.as_bytes()) {
        return Err("desktop checksum mismatch".into());
    }
    let destination = base.join(next);
    if destination.exists() {
        if fs::read_to_string(destination.join("sha256"))? != digest {
            return Err("existing desktop has a different checksum".into());
        }
    } else {
        let staging = work.join("staging");
        fs::create_dir(&staging)?;
        fs::set_permissions(&staging, fs::Permissions::from_mode(0o755))?;
        run(Command::new("/usr/bin/tar")
            .args(["--no-same-owner", "--same-permissions", "-xzf"])
            .arg(archive)
            .arg("-C")
            .arg(&staging)
            .args(APPS))?;
        validate(&staging)?;
        fs::write(staging.join("sha256"), digest)?;
        File::open(staging.join("sha256"))?.sync_all()?;
        for app in APPS {
            File::open(staging.join(app))?.sync_all()?;
        }
        File::open(&staging)?.sync_all()?;
        fs::rename(staging, destination)?;
    }
    activate(base, &current, next, false)
}

fn main() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let action = args.first().map(String::as_str).unwrap_or("check");
    if args.len() > 1
        || !matches!(
            action,
            "check" | "install" | "rollback" | "local" | "restore" | "--apply-local"
        )
    {
        return Err("usage: senin-update [check|install|local|rollback|restore]".into());
    }
    let base = Path::new("/usr/local/lib/senin");
    if action == "local" {
        return local::build();
    }
    let parent = if action == "check" {
        Path::new("/tmp")
    } else {
        base
    };
    let temp = Command::new("/usr/bin/mktemp")
        .arg("-d")
        .arg(parent.join(".senin.XXXXXXXX"))
        .output()?;
    if !temp.status.success() {
        return Err("cannot create working directory. Use sudo for install or rollback".into());
    }
    let work = Path::new(std::str::from_utf8(&temp.stdout)?.trim());
    let result = if action == "--apply-local" {
        local::install(base, work, std::io::stdin().lock())
    } else {
        update(base, work, action, download)
    };
    fs::remove_dir_all(work)?;
    result
}
