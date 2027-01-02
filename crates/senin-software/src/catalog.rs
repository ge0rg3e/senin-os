use senin_ui::Mark;
use std::{
    collections::{HashMap, HashSet},
    io::{self, BufRead, BufReader},
    path::Path,
    process::{Command, Stdio},
};

pub const PAGES: [&str; 8] = [
    "Explore",
    "Installed",
    "App Updates",
    "Internet",
    "Productivity",
    "Multimedia",
    "Development",
    "Utilities",
];

pub enum Icon {
    Native(Mark),
    Png(&'static [u8]),
}
pub struct Package {
    pub id: String,
    pub name: String,
    pub description: String,
    pub category: usize,
    pub size: u64,
    pub version: String,
    pub installed: Option<String>,
    pub pending: bool,
    pub desktop: bool,
    pub icon: Icon,
    pub shots: &'static [(&'static str, &'static [u8])],
}
impl Package {
    pub fn driver(&self) -> bool {
        driver_package(&self.id)
    }
    pub fn native(&self) -> bool {
        matches!(self.icon, Icon::Native(_))
    }
    pub fn removable(&self) -> bool {
        self.installed.is_some()
            && self.desktop
            && !self.native()
            && !crate::removal::protected(&self.id)
    }
    pub fn matches(&self, page: usize, query: &str) -> bool {
        let included = match page {
            0 => self.desktop,
            1 => self.desktop && self.installed.is_some(),
            2 => self.desktop && self.pending,
            n => self.desktop && self.category == n,
        };
        included
            && (query.is_empty()
                || self.id.contains(query)
                || self.name.to_lowercase().contains(query)
                || self.description.to_lowercase().contains(query))
    }
}
pub fn bytes(n: u64) -> String {
    match n {
        0 => "Size unknown".into(),
        1..=999999 => format!("{} kB", n.div_ceil(1000)),
        _ => format!("{:.1} MB", n as f64 / 1e6),
    }
}
pub fn valid_id(s: &str) -> bool {
    s.len() >= 2
        && s.len() <= 200
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && !s.ends_with(['-', '+'])
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"+.-".contains(&b))
}
pub const PICKS: &[(&str, &str, usize)] = &[
    ("galculator", "Galculator", 4),
    ("mousepad", "Mousepad", 4),
    ("inkscape", "Inkscape", 5),
    ("firefox-esr", "Firefox ESR", 3),
    ("vlc", "VLC", 5),
    ("thunderbird", "Thunderbird", 3),
    ("gimp", "GIMP", 5),
    ("krita", "Krita", 5),
    ("audacity", "Audacity", 5),
    ("blender", "Blender", 5),
    ("libreoffice-writer", "LibreOffice Writer", 4),
    ("libreoffice-calc", "LibreOffice Calc", 4),
    ("filezilla", "FileZilla", 3),
    ("transmission-gtk", "Transmission", 3),
    ("chromium", "Chromium", 3),
    ("geany", "Geany", 6),
    ("gitg", "Gitg", 6),
    ("meld", "Meld", 6),
    ("keepassxc", "KeePassXC", 7),
    ("brave-origin", "Brave Origin", 3),
    ("discord", "Discord", 3),
    ("spotify-client", "Spotify", 5),
    ("evince", "Evince", 4),
    ("mpv", "mpv", 5),
    ("obs-studio", "OBS Studio", 5),
    ("qbittorrent", "qBittorrent", 3),
];
pub(crate) fn driver_package(id: &str) -> bool {
    [
        "firmware-",
        "xserver-xorg-video-",
        "nvidia-driver",
        "nvidia-kernel-",
        "libnvidia-",
        "nvidia-vulkan-",
        "mesa-vulkan-",
        "mesa-va-",
        "mesa-vdpau-",
    ]
    .iter()
    .any(|prefix| id.starts_with(prefix))
        || matches!(
            id,
            "intel-microcode"
                | "amd64-microcode"
                | "libgl1-mesa-dri"
                | "libegl-mesa0"
                | "nvidia-smi"
                | "nvidia-detect"
        )
}

fn category(section: &str) -> usize {
    match section.rsplit('/').next().unwrap_or_default() {
        "web" | "net" | "mail" | "comm" | "news" => 3,
        "editors" | "office" | "text" | "math" | "science" | "education" => 4,
        "graphics" | "video" | "sound" | "games" => 5,
        "devel" | "debug" | "vcs" | "interpreters" => 6,
        _ => 7,
    }
}
fn icon(id: &str, cat: usize) -> Icon {
    let data: &[u8] = match (id, cat) {
        ("galculator", _) | ("libreoffice-calc", _) => include_bytes!("../assets/calc.png"),
        (_, 3) => include_bytes!("../assets/horizon.png"),
        (_, 4) => include_bytes!("../assets/notes.png"),
        (_, 5) => include_bytes!("../assets/palette.png"),
        (_, 6) => include_bytes!("../../../icons/senin-terminal.png"),
        _ => include_bytes!("../assets/orbit.png"),
    };
    Icon::Png(data)
}
fn native() -> Vec<Package> {
    let root = Path::new("/usr/local/lib/senin/current");
    let version = root
        .canonicalize()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let mut list = Vec::new();
    let mut add = |id: &str,
                   name: &str,
                   desc: &str,
                   cat,
                   mark,
                   shots: &'static [(&'static str, &'static [u8])]| {
        if !root.join(id).is_file() {
            return;
        }
        list.push(Package {
            id: id.into(),
            name: name.into(),
            description: desc.into(),
            category: cat,
            size: 0,
            version: version.clone(),
            installed: Some(version.clone()),
            pending: false,
            desktop: true,
            icon: Icon::Native(mark),
            shots,
        });
    };
    add(
        "senin-media",
        "Media",
        "Music & video player",
        5,
        Mark::Media,
        &[
            ("Lake in Media", include_bytes!("../assets/lake.png")),
            ("Browsing photos", include_bytes!("../assets/next.png")),
            ("Rotating a photo", include_bytes!("../assets/rotate.png")),
        ],
    );
    add(
        "senin-terminal",
        "Terminal",
        "Command line",
        6,
        Mark::Terminal,
        &[(
            "Terminal on the Senin desktop",
            include_bytes!("../assets/apps.png"),
        )],
    );
    add(
        "senin-files",
        "Files",
        "File manager",
        7,
        Mark::Files,
        &[
            ("Files in dark mode", include_bytes!("../assets/dark.png")),
            ("Files in light mode", include_bytes!("../assets/light.png")),
        ],
    );
    add(
        "senin-editor",
        "Editor",
        "Text & code editor",
        6,
        Mark::Editor,
        &[(
            "Editor and Terminal",
            include_bytes!("../assets/editor.png"),
        )],
    );
    add(
        "senin-task-manager",
        "Task Manager",
        "System monitor",
        7,
        Mark::TaskManager,
        &[],
    );
    add(
        "senin-calculator",
        "Calculator",
        "Arithmetic and calculation history",
        7,
        Mark::Calculator,
        &[],
    );
    add(
        "senin-calendar",
        "Calendar",
        "Events and schedules",
        7,
        Mark::Calendar,
        &[],
    );
    add(
        "senin-settings",
        "Settings",
        "Desktop and system settings",
        7,
        Mark::Settings,
        &[],
    );
    list
}

fn read(program: &str, args: &[&str]) -> io::Result<String> {
    let output = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!("{program} failed")));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
#[derive(Default)]
struct Index {
    installed: HashMap<String, (String, String)>,
    desktop: HashSet<String>,
    upgrades: HashMap<String, String>,
    packages: HashMap<String, Package>,
}
impl Index {
    fn record(&mut self, record: &str) {
        let Some(id) = record
            .lines()
            .next()
            .and_then(|s| s.strip_prefix("Package: "))
        else {
            return;
        };
        if !valid_id(id) || self.packages.contains_key(id) {
            return;
        }
        let pick = PICKS.iter().find(|p| p.0 == id);
        let desktop = !driver_package(id)
            && (pick.is_some()
                || self.desktop.contains(id)
                || record.contains("x11::application")
                || record.contains("interface::graphical") && record.contains("role::program"));
        if !desktop && !self.upgrades.contains_key(id) {
            return;
        }
        let field = |key: &str| {
            record
                .lines()
                .find_map(|s| s.strip_prefix(key))
                .unwrap_or_default()
        };
        if !matches!(field("Architecture: "), "amd64" | "all") {
            return;
        }
        let cat = pick.map_or_else(|| category(field("Section: ")), |p| p.2);
        let sdk_name = field("X-Senin-Name: ");
        let name = if id.starts_with("senin-app-") && !sdk_name.is_empty() {
            sdk_name
        } else {
            pick.map_or(id, |p| p.1)
        };
        let installed = self.installed.get(id).map(|p| p.0.clone());
        let candidate = self.upgrades.get(id);
        let pending = installed.is_some() && candidate.is_some();
        let version = candidate
            .or(installed.as_ref())
            .cloned()
            .unwrap_or_else(|| field("Version: ").to_owned());
        self.packages.insert(
            id.into(),
            Package {
                id: id.into(),
                name: name.into(),
                description: field("Description: ").into(),
                category: cat,
                size: field("Size: ").parse().unwrap_or(0),
                version,
                installed,
                pending,
                desktop,
                icon: icon(id, cat),
                shots: &[],
            },
        );
    }
    fn finish(mut self) -> Vec<Package> {
        for (id, (old, desc)) in self.installed {
            if !valid_id(&id) || self.packages.contains_key(&id) {
                continue;
            }
            // Third-party packages can register a launcher in postinst, so
            // dpkg-query may only know about their private desktop file.
            let pick = PICKS.iter().find(|p| p.0 == id);
            let desktop = (pick.is_some() || self.desktop.contains(&id)) && !driver_package(&id);
            let pending = self.upgrades.contains_key(&id);
            if !desktop && !pending {
                continue;
            }
            let cat = pick.map_or(7, |p| p.2);
            self.packages.insert(
                id.clone(),
                Package {
                    name: pick.map_or(id.as_str(), |p| p.1).into(),
                    description: desc,
                    category: cat,
                    size: 0,
                    version: self.upgrades.remove(&id).unwrap_or_else(|| old.clone()),
                    installed: Some(old),
                    pending,
                    desktop,
                    icon: icon(&id, cat),
                    id,
                    shots: &[],
                },
            );
        }
        let mut apps: Vec<_> = self.packages.into_values().collect();
        apps.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        apps
    }
}
pub fn load() -> io::Result<Vec<Package>> {
    let mut packages = packages()?;
    packages.retain(|p| p.desktop);
    packages.extend(native());
    Ok(packages)
}

pub fn system_updates() -> io::Result<Vec<Package>> {
    let mut packages = packages()?;
    packages.retain(|p| p.pending && !p.desktop);
    Ok(packages)
}

fn packages() -> io::Result<Vec<Package>> {
    let mut index = Index::default();
    let status = read(
        "/usr/bin/dpkg-query",
        &[
            "-W",
            "-f=${Package}\t${db:Status-Status}\t${Version}\t${binary:Summary}\n",
        ],
    )?;
    for line in status.lines() {
        let mut f = line.splitn(4, '\t');
        if let (Some(id), Some("installed"), Some(v), Some(desc)) =
            (f.next(), f.next(), f.next(), f.next())
        {
            index.installed.insert(id.into(), (v.into(), desc.into()));
        }
    }
    if let Ok(owners) = read(
        "/usr/bin/dpkg-query",
        &["-S", "/usr/share/applications/*.desktop"],
    ) {
        for line in owners.lines() {
            if let Some((id, _)) = line.split_once(':') {
                index.desktop.insert(id.into());
            }
        }
    }
    for line in read("/usr/bin/apt", &["list", "--upgradable"])?.lines() {
        let mut f = line.split_whitespace();
        if let (Some(pkg), Some(version)) = (f.next(), f.next()) {
            if let Some((id, _)) = pkg.split_once('/') {
                index.upgrades.insert(id.into(), version.into());
            }
        }
    }
    let mut child = Command::new("/usr/bin/apt-cache")
        .arg("dumpavail")
        .env("LC_ALL", "C")
        .stdout(Stdio::piped())
        .spawn()?;
    let mut data = BufReader::new(child.stdout.take().unwrap());
    let mut buf = Vec::new();
    loop {
        let n = data.read_until(b'\n', &mut buf)?;
        if n <= 1 {
            index.record(&String::from_utf8_lossy(&buf));
            buf.clear();
            if n == 0 {
                break;
            }
        }
    }
    if !child.wait()?.success() {
        return Err(io::Error::other("Could not read the APT index"));
    }
    Ok(index.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn published_sdk_app_is_searchable_before_installation() {
        let mut index = Index::default();
        index.record("Package: senin-app-org.example.notes\nArchitecture: amd64\nVersion: 1.0.0\nSection: utils\nTag: interface::graphical, role::program\nX-Senin-Name: Quick Notes\n");
        let apps = index.finish();
        assert_eq!(apps.len(), 1);
        assert!(apps[0].matches(0, "quick notes"));
        assert_eq!(apps[0].name, "Quick Notes");
        assert_eq!(apps[0].id, "senin-app-org.example.notes");
        assert!(apps[0].installed.is_none());
    }

    #[test]
    fn installed_app_with_postinstall_launcher_is_searchable() {
        for available in [true, false] {
            let mut index = Index::default();
            index
                .installed
                .insert("spotify-client".into(), ("1".into(), "Music player".into()));
            if available {
                index.record("Package: spotify-client\nArchitecture: amd64\nSection: sound\n");
            }
            let apps = index.finish();
            assert_eq!(apps.len(), 1);
            assert!(apps[0].matches(1, "spotify"));
            assert_eq!(apps[0].name, "Spotify");
            assert_eq!(PAGES[apps[0].category], "Multimedia");
        }
    }

    #[test]
    fn updates_have_one_owner() {
        let mut index = Index::default();
        for (id, tag) in [
            ("vlc", ""),
            ("libc6", ""),
            ("mesa-vulkan-drivers", "x11::application"),
        ] {
            index
                .installed
                .insert(id.into(), ("1".into(), String::new()));
            index.upgrades.insert(id.into(), "2".into());
            index.record(&format!("Package: {id}\nArchitecture: amd64\nTag: {tag}\n"));
        }
        let packages = index.finish();
        assert_eq!(packages.len(), 3);
        for p in packages {
            assert!(p.pending);
            assert_eq!(p.matches(2, ""), p.id == "vlc");
            assert_eq!(p.driver(), p.id == "mesa-vulkan-drivers");
            assert_eq!(!p.desktop && !p.driver(), p.id == "libc6");
        }
    }
}
