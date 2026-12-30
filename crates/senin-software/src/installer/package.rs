use super::{Message, Password};
use senin_software::catalog::{bytes, valid_id};
use std::{
    fs,
    io::{self, BufRead, BufReader, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    sync::mpsc::{self, Sender},
    time::Duration,
};

pub(super) struct Package {
    // APT must install the same archive the user reviewed, even if the
    // browser replaces the original download while this window is open.
    staging: tempfile::TempDir,
    pub name: String,
    pub version: String,
    pub arch: String,
    pub maintainer: String,
    pub size: String,
    pub description: String,
    pub installed: Option<String>,
}

fn installed(name: &str, arch: &str) -> io::Result<Option<String>> {
    let output = Command::new("/usr/bin/dpkg-query")
        .args([
            "-W",
            "-f=${db:Status-Status}\t${Version}\t${Architecture}\n",
            "--",
            name,
        ])
        .output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text.lines().find_map(
        |line| match line.split('\t').collect::<Vec<_>>().as_slice() {
            ["installed", version, a] if *a == arch || *a == "all" || arch == "all" => {
                Some(version.to_string())
            }
            _ => None,
        },
    ))
}

impl Package {
    pub fn inspect(path: &Path) -> io::Result<Self> {
        if !path.is_file() {
            return Err(io::Error::other("Choose a local Debian package file."));
        }
        let staging = tempfile::Builder::new()
            .prefix("senin-install-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")?;
        let archive = staging.path().join("package.deb");
        let mut source = fs::File::open(path)?;
        io::copy(&mut source, &mut fs::File::create_new(&archive)?)?;
        let output = Command::new("/usr/bin/dpkg-deb")
            .arg("--field")
            .arg(&archive)
            .args([
                "Package",
                "Version",
                "Architecture",
                "Maintainer",
                "Installed-Size",
                "Description",
            ])
            .output()?;
        let invalid = || {
            io::Error::other("This file is not a valid Debian package. Try downloading it again.")
        };
        if !output.status.success() {
            return Err(invalid());
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let field = |key: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(key))
                .unwrap_or("")
                .trim()
                .to_owned()
        };
        let name = field("Package:");
        let version = field("Version:");
        let arch = field("Architecture:");
        if !valid_id(&name) || version.is_empty() || arch.is_empty() {
            return Err(invalid());
        }
        let installed = installed(&name, &arch)?;
        let mut description = field("Description:");
        description.push('\n');
        for line in text
            .lines()
            .skip_while(|l| !l.starts_with("Description:"))
            .skip(1)
            .take_while(|l| l.starts_with(' '))
        {
            if description.len() > 8192 {
                break;
            }
            if line.trim() == "." {
                description.push('\n')
            } else {
                description.push(' ');
                description.push_str(line.trim());
            }
        }
        Ok(Self {
            staging,
            name,
            version,
            arch,
            installed,
            description,
            size: bytes(
                field("Installed-Size:")
                    .parse::<u64>()
                    .unwrap_or(0)
                    .saturating_mul(1024),
            ),
            maintainer: field("Maintainer:"),
        })
    }

    pub fn action(&self) -> &'static str {
        match &self.installed {
            None => "Install",
            Some(v) if *v == self.version => "Reinstall",
            Some(_) => "Update",
        }
    }

    fn apt(&self, command: &mut Command) {
        command.args([
            "--no-remove",
            "--assume-yes",
            "-o",
            "Dpkg::Options::=--force-confold",
        ]);
        if self.action() == "Reinstall" {
            command.arg("--reinstall");
        }
        command
            .arg("install")
            .arg(self.staging.path().join("package.deb"));
    }

    pub fn plan(&self) -> io::Result<String> {
        let mut command = Command::new("/usr/bin/apt-get");
        command.env("LC_ALL", "C").arg("--simulate");
        self.apt(&mut command);
        let output = command.output()?;
        let text = String::from_utf8_lossy(&output.stdout);
        if text.contains("will be DOWNGRADED") {
            return Err(io::Error::other(
                "A newer version is installed. Choose a newer package to continue.",
            ));
        }
        if !output.status.success() || text.lines().any(|l| l.starts_with("Remv ")) {
            let error = String::from_utf8_lossy(&output.stderr);
            let reason = text
                .lines()
                .filter(|l| l.contains("Depends:") || l.contains("Conflicts:"))
                .take(3)
                .collect::<Vec<_>>()
                .join(" ");
            return Err(io::Error::other(format!("{reason} {}", error.trim())));
        }
        let changes = text
            .lines()
            .filter_map(|l| l.strip_prefix("Inst ")?.split_whitespace().next())
            .collect::<Vec<_>>();
        let extra = changes
            .iter()
            .filter(|id| id.split(':').next() != Some(self.name.as_str()))
            .copied()
            .collect::<Vec<_>>();
        if changes.len() == extra.len() {
            return Err(io::Error::other(
                "APT could not prepare this version for installation.",
            ));
        }
        Ok(if extra.is_empty() {
            "No additional packages needed".into()
        } else {
            format!(
                "{} other packages will change · {}",
                extra.len(),
                extra.join(", ")
            )
        })
    }

    pub fn install(&self, tx: &Sender<Message>) -> io::Result<()> {
        // Only respond to this sudo invocation's prompt. In particular, never
        // pipe a password into APT on systems with passwordless sudo.
        let prompt = self.staging.path().file_name().unwrap().to_string_lossy();
        let mut command = Command::new("/usr/bin/sudo");
        command.args([
            "-k",
            "-S",
            "-p",
            &format!("{prompt}\n"),
            "DEBIAN_FRONTEND=noninteractive",
            "/usr/bin/apt-get",
        ]);
        self.apt(&mut command);
        command.args(["-o", "APT::Status-Fd=2"]);
        run_apt(command, &prompt, tx)?;
        if installed(&self.name, &self.arch)?.as_deref() != Some(&self.version) {
            return Err(io::Error::other(
                "Could not verify the installed package version.",
            ));
        }
        Ok(())
    }
}

fn run_apt(mut command: Command, prompt: &str, tx: &Sender<Message>) -> io::Result<()> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take();
    let mut error = String::new();
    let mut cancelled = false;
    for raw in BufReader::new(child.stderr.take().unwrap())
        .split(b'\n')
        .map_while(Result::ok)
    {
        let line = String::from_utf8_lossy(&raw).trim_end().to_owned();
        if line == prompt {
            let (send, recv) = mpsc::channel::<Password>();
            if let Some(writer) = input.take() {
                let _ = tx.send(Message::Authenticate(send));
                if let Ok(secret) = recv.recv_timeout(Duration::from_secs(90)) {
                    let mut writer = writer;
                    let _ = writer
                        .write_all(secret.as_bytes())
                        .and_then(|_| writer.write_all(b"\n"));
                } else {
                    cancelled = true;
                }
            } else {
                error = "Authentication failed. Check your password and try again.".into();
            }
        } else if line.starts_with("pmstatus:") || line.starts_with("dlstatus:") {
            let mut fields = line.splitn(4, ':').skip(2);
            if let Some(n) = fields.next().and_then(|s| s.parse::<f32>().ok()) {
                let note = fields.next().unwrap_or_default();
                let _ = tx.send(Message::Progress(note.to_owned(), n.clamp(0., 100.)));
            }
        } else if line.starts_with("E:") || error.is_empty() {
            error = line;
        }
    }
    if !child.wait()?.success() {
        if cancelled {
            return Err(io::Error::other("Installation cancelled."));
        }
        return Err(io::Error::other(if error.is_empty() {
            "Installation failed. Check your connection and try again.".into()
        } else {
            error
        }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    fn fixture(depends: &str) -> io::Result<Package> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("app");
        fs::create_dir_all(root.join("DEBIAN"))?;
        fs::write(root.join("DEBIAN/control"),format!("Package: senin-installer-test-fixture\nVersion: 1.2-3\nArchitecture: all\nMaintainer: Test <test@example.org>\nInstalled-Size: 123\n{depends}Description: Example\n More text\n"))?;
        let file = dir.path().join("download copy.deb");
        assert!(Command::new("/usr/bin/dpkg-deb")
            .args(["--root-owner-group", "--build"])
            .arg(root)
            .arg(&file)
            .status()?
            .success());
        Package::inspect(&file)
    }

    #[test]
    fn reviews_a_private_snapshot_and_plans_without_installing() -> io::Result<()> {
        let mut package = fixture("")?;
        assert_eq!(
            package.staging.path().metadata()?.permissions().mode() & 0o077,
            0
        );
        assert!(package.description.contains("More text"));
        assert_eq!(package.action(), "Install");
        assert!(package.plan()?.contains("No additional"));
        package.installed = Some("1".into());
        assert_eq!(package.action(), "Update");
        package.installed = Some(package.version.clone());
        assert_eq!(package.action(), "Reinstall");
        Ok(())
    }

    #[test]
    fn rejects_invalid_archives_and_unavailable_dependencies() -> io::Result<()> {
        let file = tempfile::NamedTempFile::new()?;
        assert!(Package::inspect(file.path()).is_err());
        assert!(fixture("Depends: senin-not-a-real-dependency\n")?
            .plan()
            .is_err());
        Ok(())
    }

    #[test]
    fn prompt_and_progress_are_handled_without_running_sudo() {
        let (tx, rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            let mut command = Command::new("/bin/sh");
            command.args([
                "-c",
                r#"echo challenge >&2
                read -r answer
                [ "$answer" = example ] || exit 1
                echo 'pmstatus:example:56.2:Setting up example' >&2"#,
            ]);
            run_apt(command, "challenge", &tx)
        });
        let Message::Authenticate(reply) = rx.recv().unwrap() else {
            panic!()
        };
        reply.send(Password::new("example".into())).unwrap();
        let Message::Progress(note, n) = rx.recv().unwrap() else {
            panic!()
        };
        assert_eq!(note, "Setting up example");
        assert_eq!(n, 56.2);
        worker.join().unwrap().unwrap();
    }
}
