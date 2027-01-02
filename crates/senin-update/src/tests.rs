use super::*;
use std::os::unix::fs::PermissionsExt;

#[test]
fn stable_versions_are_numeric() {
    assert!(version("1.10.0").unwrap() > version("1.9.9").unwrap());
    for bad in [
        "../1.0", "1.0.0-rc", "01.2.3", "1.0", "1.0.0.1", "1..0", "+1.2.3",
    ] {
        assert!(version(bad).is_err());
    }
}

#[test]
fn signed_release_and_rollback() -> Result<()> {
    let temp = Command::new("mktemp").arg("-d").output()?;
    assert!(temp.status.success());
    let root = Path::new(std::str::from_utf8(&temp.stdout)?.trim());
    // Cross-compiled tests run inside the guest, away from the build tree.
    let repo = root.join("distro/common");
    fs::create_dir_all(&repo)?;
    let notices = root.join("icons/conflux");
    fs::create_dir_all(&notices)?;
    for name in ["README.md", "CREDITS.md", "LICENSE"] {
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../icons/conflux")
                .join(name),
            notices.join(name),
        )?;
    }
    fs::write(
        repo.join("desktop.sh"),
        include_bytes!("../../../distro/common/desktop.sh"),
    )?;
    fs::write(
        repo.join("package-desktop.sh"),
        include_bytes!("../../../distro/common/package-desktop.sh"),
    )?;
    let common = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../distro/common");
    for folder in ["sounds", "audio"] {
        let dest = repo.join(folder);
        fs::create_dir(&dest)?;
        for file in fs::read_dir(common.join(folder))? {
            let file = file?;
            fs::copy(file.path(), dest.join(file.file_name()))?;
        }
    }
    let base = root.join("image/usr/local/lib/senin");
    let assets = root.join("release");
    let work = root.join("work");
    fs::create_dir(&work)?;
    for app in APPS {
        fs::copy("/usr/bin/true", root.join(app))?;
    }
    run(Command::new("openssl").current_dir(root).args([
        "genpkey",
        "-algorithm",
        "Ed25519",
        "-out",
        "private.pem",
    ]))?;
    run(Command::new("bash")
        .arg(repo.join("desktop.sh"))
        .arg(root)
        .arg(root.join("image"))
        .env("SENIN_VERSION", "1.9.0")
        .env_remove("SENIN_UPDATE_PUBLIC_KEY"))?;
    // The previous desktop predates Task Manager, Software, Calendar and Calculator.
    fs::remove_file(base.join("1.9.0/senin-software"))?;
    fs::remove_file(base.join("1.9.0/senin-task-manager"))?;
    fs::remove_file(base.join("1.9.0/senin-calendar"))?;
    fs::remove_file(base.join("1.9.0/senin-calculator"))?;
    assert!(validate(&base.join("1.9.0")).is_err());
    run(Command::new("openssl")
        .current_dir(root)
        .args(["pkey", "-in", "private.pem", "-pubout", "-out"])
        .arg(base.join("public.pem")))?;
    run(Command::new("bash")
        .arg(repo.join("package-desktop.sh"))
        .arg(root)
        .arg(&assets)
        .env("SENIN_VERSION", "1.10.0")
        .env_remove("SENIN_UPDATE_PUBLIC_KEY"))?;
    run(Command::new("openssl").current_dir(&assets).args([
        "pkeyutl",
        "-sign",
        "-rawin",
        "-inkey",
        "../private.pem",
        "-in",
        "desktop.txt",
        "-out",
        "desktop.sig",
    ]))?;
    let fetch = |url: &str, path: &Path| -> Result<()> {
        let name = match url {
            "latest/download/desktop.txt" => "desktop.txt",
            "latest/download/desktop.sig" => "desktop.sig",
            "download/v1.10.0/senin-desktop-amd64.tar.gz" => PACKAGE,
            _ => panic!("unexpected URL {url}"),
        };
        fs::copy(assets.join(name), path)?;
        Ok(())
    };
    let candidate = release(&base, &work, "1.9.0", fetch)?.unwrap();
    assert_eq!(candidate.0, "1.10.0");
    assert!(release(&base, &work, "1.10.0", fetch)?.is_none());
    assert!(release(&base, &work, "2.0.0+local.1", fetch)?.is_none());
    update(&base, &work, "check", fetch)?;
    assert!(!work.join(PACKAGE).exists());
    for bad in ["desktop.sig", PACKAGE] {
        let original = fs::read(assets.join(bad))?;
        fs::write(assets.join(bad), "corrupted")?;
        assert!(update(&base, &work, "install", fetch).is_err());
        assert_eq!(installed(&base, "current")?, "1.9.0");
        fs::write(assets.join(bad), original)?;
    }
    update(&base, &work, "install", fetch)?;
    assert_eq!(installed(&base, "current")?, "1.10.0");
    assert!(base.join("1.10.0/sounds/startup.wav").is_file());
    assert!(base.join("1.10.0/sounds/error.wav").is_file());
    assert!(root
        .join("image/usr/local/share/senin/sounds/startup.wav")
        .is_file());
    assert_eq!(
        base.join("current").metadata()?.permissions().mode() & 0o777,
        0o755
    );
    run(&mut Command::new(
        root.join("image/usr/local/bin/senin-compositor"),
    ))?;
    update(&base, &work, "install", fetch)?;
    update(&base, &work, "rollback", fetch)?;
    assert_eq!(installed(&base, "current")?, "1.9.0");
    update(&base, &work, "install", fetch)?;
    assert_eq!(installed(&base, "current")?, "1.10.0");
    let mut payload = Vec::new();
    local::send(root, &mut payload)?;
    let partial = root.join("partial");
    fs::create_dir(&partial)?;
    assert!(local::install(&base, &partial, &payload[..payload.len() - 1]).is_err());
    assert_eq!(installed(&base, "current")?, "1.10.0");
    local::install(&base, &work, &payload[..])?;
    let first = installed(&base, "current")?;
    assert!(first.starts_with("1.10.0+local."));
    local::install(&base, &work, &payload[..])?;
    assert_ne!(installed(&base, "current")?, first);
    update(&base, &work, "check", fetch)?;
    update(&base, &work, "rollback", fetch)?;
    assert_eq!(installed(&base, "current")?, first);
    update(&base, &work, "restore", fetch)?;
    assert_eq!(installed(&base, "current")?, "1.10.0");
    fs::remove_dir_all(root)?;
    Ok(())
}
