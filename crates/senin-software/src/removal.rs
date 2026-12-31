//! Resolve a launcher to its installation, independently of its name or Exec line.
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    path: PathBuf,
    target: Target,
}
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    Package(String),
    Local(String),
}

pub(crate) fn protected(id: &str) -> bool {
    !crate::catalog::valid_id(id)
        || crate::catalog::driver_package(id)
        || (id.starts_with("senin-") && !id.starts_with("senin-app-"))
        || include_str!("../../../distro/iso/config/package-lists/senin.list.chroot")
            .lines()
            .any(|name| name.trim() == id)
        || matches!(
            id,
            "brave-origin"
                | "brave-browser"
                | "xwayland"
                | "xterm"
                | "picom"
                | "gcr"
                | "vim-common"
                | "python3.13"
        )
}

fn optional(record: &str) -> Option<&str> {
    let mut fields = record.split('\t');
    let id = fields.next()?;
    if protected(id)
        || fields.next()? != "installed"
        || fields.next()? != "no"
        || fields.next()? != "no"
        || !matches!(fields.next()?, "optional" | "extra" | "")
    {
        return None;
    }
    let section = fields.next()?.rsplit('/').next()?;
    if !matches!(
        section,
        "web"
            | "net"
            | "graphics"
            | "editors"
            | "video"
            | "sound"
            | "games"
            | "devel"
            | "education"
            | "office"
            | "science"
            | "text"
            | "utils"
            | "misc"
            | "mail"
            | "math"
            | "communication"
    ) && !crate::catalog::PICKS.iter().any(|pick| pick.0 == id)
    {
        return None;
    }
    Some(id)
}

fn query(args: &[&str]) -> Option<String> {
    let out = Command::new("/usr/bin/dpkg-query")
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

pub struct Installations {
    owners: HashMap<PathBuf, String>,
    data: Option<PathBuf>,
}
impl Installations {
    pub fn scan() -> Self {
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::home_dir().map(|p| p.join(".local/share")));
        let records = query(&[
            "-W",
            concat!(
                "-f=${Package}\\t${db:Status-Status}\\t${Essential}\\t",
                "${Protected}\\t${Priority}\\t${Section}\\n"
            ),
        ])
        .unwrap_or_default();
        let eligible: std::collections::HashSet<_> = records.lines().filter_map(optional).collect();
        let mut owners = HashMap::new();
        for line in query(&["-S", "/usr/share/applications/*.desktop"])
            .unwrap_or_default()
            .lines()
        {
            if let Some((id, path)) = line.split_once(": ") {
                if eligible.contains(id)
                    && Path::new(path).parent() == Some(Path::new("/usr/share/applications"))
                {
                    owners.insert(PathBuf::from(path), id.to_owned());
                }
            }
        }
        // These packages generate launchers outside their dpkg file lists.
        for (path, id) in [
            ("/usr/share/applications/spotify.desktop", "spotify-client"),
            (
                "/usr/local/share/applications/steam.desktop",
                "steam-launcher",
            ),
        ] {
            if eligible.contains(id) {
                owners
                    .entry(PathBuf::from(path))
                    .or_insert_with(|| id.to_owned());
            }
        }
        Self { owners, data }
    }
    pub fn resolve(&self, path: &Path) -> Option<Removal> {
        if path.extension()? != "desktop" || !path.is_file() {
            return None;
        }
        let target = if let Some(id) = self.owners.get(path) {
            Target::Package(id.clone())
        } else {
            let data = self.data.as_ref()?;
            if path.is_symlink() || path.parent()? != data.join("applications") {
                return None;
            }
            let id = path.file_stem()?.to_str()?;
            if id.split('.').count() < 3
                || !id.split('.').all(|part| {
                    part.starts_with(|c: char| c.is_ascii_alphabetic())
                        && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                })
            {
                return None;
            }
            let folder = data.join("senin/apps").join(id);
            let marker = folder.join(".senin-sdk");
            if !folder.symlink_metadata().ok()?.is_dir()
                || !marker.symlink_metadata().ok()?.is_file()
                || fs::read_to_string(marker).ok()? != id
            {
                return None;
            }
            let tag = format!("X-Senin-SDK={id}");
            if !fs::read_to_string(path)
                .ok()?
                .lines()
                .any(|line| line == tag)
            {
                return None;
            }
            Target::Local(id.to_owned())
        };
        Some(Removal {
            path: path.to_owned(),
            target,
        })
    }
}
impl Removal {
    pub fn id(&self) -> &str {
        match &self.target {
            Target::Package(id) | Target::Local(id) => id,
        }
    }
    pub fn local(&self) -> bool {
        matches!(self.target, Target::Local(_))
    }
    pub(crate) fn execute(&self) -> io::Result<()> {
        self.execute_with(&Installations::scan())
    }
    fn execute_with(&self, index: &Installations) -> io::Result<()> {
        if index.resolve(&self.path).as_ref() != Some(self) {
            return Err(io::Error::other(
                "Application changed. Reopen Start and try again.",
            ));
        }
        match &self.target {
            Target::Package(id) => crate::apt::Task::Remove(id.clone()).execute(),
            Target::Local(id) => {
                let folder = index.data.as_ref().unwrap().join("senin/apps").join(id);
                let binary = format!(
                    "senin-app-{}",
                    id.to_ascii_lowercase().replace('_', "-").replace('.', "_")
                );
                for file in [
                    folder.join(binary),
                    folder.join("app"),
                    folder.join("icon.png"),
                    self.path.clone(),
                    folder.join(".senin-sdk"),
                ] {
                    if let Err(e) = fs::remove_file(file) {
                        if e.kind() != io::ErrorKind::NotFound {
                            return Err(e);
                        }
                    }
                }
                if folder.read_dir()?.next().is_none() {
                    fs::remove_dir(folder)?;
                }
                Ok(())
            }
        }
    }
}

#[test]
fn rejects_system_packages_and_non_optional_components() {
    for id in [
        "senin-files",
        "senin-compositor",
        "openbox",
        "zenity",
        "brave-browser",
        "xwayland",
        "network-manager",
        "nvidia-driver",
        "sudo",
    ] {
        assert!(optional(&format!("{id}\tinstalled\tno\tno\toptional\tutils")).is_none());
    }
    assert!(optional("notes\tinstalled\tyes\tno\toptional\tutils").is_none());
    assert!(optional("notes\tinstalled\tno\tyes\toptional\tutils").is_none());
    assert_eq!(
        optional("discord\tinstalled\tno\tno\toptional\tnet"),
        Some("discord")
    );
}

#[test]
fn local_removal_rechecks_ownership_and_keeps_unrelated_files() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let id = "org.test.Notes";
    let folder = data.join("senin/apps").join(id);
    fs::create_dir_all(&folder).unwrap();
    fs::create_dir(data.join("applications")).unwrap();
    let path = data.join("applications/org.test.Notes.desktop");
    fs::write(&path, format!("X-Senin-SDK={id}")).unwrap();
    let index = Installations {
        owners: Default::default(),
        data: Some(data.into()),
    };
    assert!(index.resolve(&path).is_none());
    let marker = folder.join(".senin-sdk");
    fs::write(&marker, id).unwrap();
    let task = index.resolve(&path).unwrap();
    fs::write(&marker, "other").unwrap();
    assert!(task.execute_with(&index).is_err());
    assert!(path.exists());
    fs::write(&marker, id).unwrap();
    fs::write(folder.join("user.txt"), "keep").unwrap();
    fs::write(folder.join("senin-app-org_test_notes"), "binary").unwrap();
    task.execute_with(&index).unwrap();
    assert!(folder.join("user.txt").exists());
    assert!(
        !path.exists() && !marker.exists() && !folder.join("senin-app-org_test_notes").exists()
    );
}

#[test]
fn only_package_owned_launchers_may_be_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    fs::create_dir(data.join("applications")).unwrap();
    let path = data.join("applications/org.test.Chat.desktop");
    let file = data.join("chat.desktop");
    fs::write(&file, "X-Senin-SDK=org.test.Chat").unwrap();
    std::os::unix::fs::symlink(&file, &path).unwrap();
    let mut index = Installations {
        owners: Default::default(),
        data: Some(data.into()),
    };
    assert!(index.resolve(&path).is_none());
    index.owners.insert(path.clone(), "chat".into());
    assert_eq!(index.resolve(&path).unwrap().id(), "chat");
}
