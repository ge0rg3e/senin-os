use super::{assets, rounded, Action, LabelStyle, Rectangle, Shell, Task, TILE_SIZE};
use std::{collections::HashMap, path::Path, sync::mpsc};

pub(super) fn aliases(desktop: &str, id: &str) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(short) = id.rsplit_once('.').map(|(_, short)| short) {
        names.push(short.to_owned());
    }
    if let Some(icon) = assets::entry_value(desktop, "Icon=") {
        if let Some(stem) = Path::new(icon).file_name().and_then(|v| v.to_str()) {
            let name = stem
                .strip_suffix(".png")
                .or_else(|| stem.strip_suffix(".svg"))
                .unwrap_or(stem);
            names.push(name.to_owned());
            if let Some(number) = name.strip_prefix("steam_icon_").filter(|s| numeric(s)) {
                names.push(format!("steam_app_{number}"));
            }
        }
    }
    if let Some(exec) = assets::entry_value(desktop, "Exec=") {
        if let Some(program) = exec
            .split_whitespace()
            .next()
            .and_then(|v| Path::new(v.trim_matches('"')).file_name()?.to_str())
        {
            if !matches!(
                program,
                "env"
                    | "sh"
                    | "bash"
                    | "flatpak"
                    | "snap"
                    | "wine"
                    | "java"
                    | "python"
                    | "python3"
                    | "steam"
            ) {
                names.push(program.to_owned());
            }
        }
    }
    names
}

fn numeric(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn key(task: &Task) -> &str {
    task.class
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&task.title)
}

// Weak matches are only artwork hints. They must never change grouping,
// launch targets or the application selected for removal.
impl Shell {
    fn hinted_icon(&self, task: &Task) -> Option<&[u8]> {
        let class = key(task);
        let class = class.strip_suffix(".desktop").unwrap_or(class);
        let mut candidates = self.installed.iter().filter(|a| {
            a.id.eq_ignore_ascii_case(class)
                || a.name.eq_ignore_ascii_case(class)
                || a.aliases
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(class))
        });
        if let Some(app) = candidates.next() {
            if candidates.next().is_none() && app.icon.is_some() {
                return app.icon.as_deref();
            }
        }
        let title = task.title.trim();
        if title.is_empty() {
            return None;
        }
        let mut matches = self
            .installed
            .iter()
            .filter(|a| a.name.eq_ignore_ascii_case(title) || a.id.eq_ignore_ascii_case(title));
        let app = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        app.icon.as_deref()
    }

    pub(crate) fn frame_icon(&self, id: super::WindowId) -> Option<&[u8]> {
        let task = self
            .tasks
            .iter()
            .find(|t| t.window == super::TaskId::Native(id))?;
        self.task_artwork(task)
    }

    pub(super) fn task_artwork<'a>(&'a self, task: &'a Task) -> Option<&'a [u8]> {
        if let Some(app) = task.app {
            return assets::tile(&Action::App(app), self.browser_icon.as_deref())
                .or(task.icon.as_deref());
        }
        self.installed_for(task)
            .and_then(|a| a.icon.as_deref())
            .or(task.icon.as_deref())
            .or_else(|| self.hinted_icon(task))
            .or_else(|| self.app_icons.get(key(task)))
    }

    pub(super) fn update_icons(&mut self) {
        let mut cache = std::mem::take(&mut self.app_icons);
        cache.tiles.retain(|name, _| {
            self.tasks.iter().any(|t| key(t) == name)
                || self
                    .installed
                    .iter()
                    .any(|a| a.id == *name && a.icon.is_none())
        });
        let mut pending = Vec::new();
        let mut request = |name: &str, label: &str, lookup: bool| {
            if cache.tiles.contains_key(name) {
                return;
            }
            let mut pixels = vec![0; (TILE_SIZE * TILE_SIZE * 4) as usize];
            let bounds = Rectangle::from_size((TILE_SIZE, TILE_SIZE).into());
            let colors = [
                [55, 95, 170, 255],
                [31, 121, 108, 255],
                [131, 75, 161, 255],
                [163, 74, 89, 255],
                [79, 91, 117, 255],
            ];
            let hash = name
                .bytes()
                .fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize));
            rounded(
                &mut pixels,
                TILE_SIZE,
                bounds,
                10,
                colors[hash % colors.len()],
            );
            let initial = label
                .chars()
                .find(|c| c.is_alphanumeric())
                .unwrap_or('?')
                .to_ascii_uppercase();
            self.draw_text(
                &mut pixels,
                TILE_SIZE,
                bounds,
                &initial.to_string(),
                LabelStyle {
                    size: 24.,
                    color: [255; 4],
                    centered: true,
                },
            );
            cache.tiles.insert(name.to_owned(), pixels);
            if lookup && name.len() <= 255 && !name.is_empty() && !name.contains('/') {
                pending.push(name.to_owned());
            }
        };
        for app in self.installed.iter().filter(|a| a.icon.is_none()) {
            request(&app.id, &app.name, true);
        }
        for task in self
            .tasks
            .iter()
            .filter(|t| t.app.is_none() && self.task_artwork(t).is_none())
        {
            let name = key(task);
            request(
                name,
                name.rsplit('.').next().unwrap_or(name),
                task.class.is_some(),
            );
        }
        cache.lookup(pending);
        self.app_icons = cache;
    }
}

#[derive(Default)]
pub(super) struct Cache {
    tiles: HashMap<String, Vec<u8>>,
    pending: Vec<String>,
    scan: Option<mpsc::Receiver<(String, Vec<u8>)>>,
}

impl Cache {
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
    pub(super) fn get(&self, name: &str) -> Option<&[u8]> {
        self.tiles.get(name).map(Vec::as_slice)
    }
    fn lookup(&mut self, names: Vec<String>) {
        self.pending.retain(|name| self.tiles.contains_key(name));
        self.pending.extend(names);
        if self.scan.is_some() || self.pending.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.scan = Some(rx);
        let names = std::mem::take(&mut self.pending);
        std::thread::spawn(move || {
            for name in names {
                let lower = name.to_ascii_lowercase();
                let steam = lower
                    .strip_prefix("steam_app_")
                    .filter(|s| numeric(s))
                    .map(|n| format!("steam_icon_{n}"));
                let short = name.rsplit_once('.').map(|(_, s)| s);
                let found = [
                    Some(name.as_str()),
                    steam.as_deref(),
                    (lower != name).then_some(&lower),
                    short,
                ]
                .into_iter()
                .flatten()
                .find_map(assets::notification_icon);
                if let Some(tile) = found {
                    if tx.send((name, tile)).is_err() {
                        break;
                    }
                }
            }
        });
    }
    pub(super) fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Some(rx) = &self.scan {
            match rx.try_recv() {
                Ok((name, icon)) => {
                    if let Some(tile) = self.tiles.get_mut(&name) {
                        *tile = icon;
                        changed = true;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => {
                    self.scan = None;
                    self.lookup(Vec::new());
                }
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::{desktop_actions, TaskId};
    fn window(class: &str, title: &str) -> Task {
        Task {
            window: TaskId::Native(42),
            class: Some(class.into()),
            title: title.into(),
            app: None,
            icon: None,
            tabs: Default::default(),
            preview: None,
            active: true,
            minimized: false,
        }
    }
    fn shell() -> Shell {
        Shell::new(Path::new("../../distro/common/background.png"), false).unwrap()
    }
    #[test]
    fn launcher_hints_only_select_artwork() {
        let mut shell = shell();
        let entry = |id: &str| desktop_actions::Installed {
            id: id.into(),
            name: "Example Game".into(),
            native: false,
            class: None,
            path: format!("/test/{id}.desktop").into(),
            search: String::new(),
            removable: false,
            aliases: aliases(
                "[Desktop Entry]\nIcon=steam_icon_123\nExec=/opt/bin/game-client %U",
                id,
            ),
            icon: Some(vec![7; 6400]),
        };
        shell.installed = vec![entry("org.example.Game")];
        for (class, title) in [
            ("steam_app_123", "Playing"),
            ("game-client", "Play"),
            ("Game", "Loading"),
            ("other", "Example Game"),
            ("org.example.Game.desktop", "Lobby"),
        ] {
            let task = window(class, title);
            assert!(shell.installed_for(&task).is_none());
            assert_eq!(shell.task_artwork(&task).unwrap()[0], 7);
        }
        let task = window("other", "Example Game");
        shell.installed.push(entry("different"));
        assert!(shell.task_artwork(&task).is_none());
        shell.tasks = vec![task];
        shell.update_icons();
        let icon = shell
            .artwork(&Action::ToggleWindow(TaskId::Native(42)))
            .unwrap();
        assert_eq!(icon.len(), 6400);
        assert_eq!(Some(icon), shell.task_artwork(&shell.tasks[0]));
        assert!(icon.iter().any(|&v| v != 0));
    }
    #[test]
    fn scalable_and_missing_launcher_icons() {
        let dir = tempfile::tempdir().unwrap();
        let svg = dir.path().join("vector.svg");
        std::fs::write(&svg,r#"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="24"><rect width="48" height="24" fill="red"/></svg>"#).unwrap();
        let pixels =
            assets::launcher_icon(&format!("[Desktop Entry]\nIcon={}", svg.display()), "test")
                .unwrap();
        assert_eq!(&pixels[0..4], &[0; 4]);
        assert_eq!(&pixels[3280..3284], &[0, 0, 255, 255]);
        std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><text x="4" y="30" font-size="26">A</text></svg>"#).unwrap();
        assert!(assets::launcher_icon(
            &format!("[Desktop Entry]\nIcon={}", svg.display()),
            "missing-1234567"
        )
        .is_some());
        std::fs::write(&svg, "invalid").unwrap();
        assert!(assets::launcher_icon(
            &format!("[Desktop Entry]\nIcon={}", svg.display()),
            "missing-1234567"
        )
        .is_none());
    }
    #[test]
    #[ignore = "inspect the local launcher inventory and a running window's metadata"]
    fn inspect_local_launchers() {
        let mut shell = shell();
        shell.installed = desktop_actions::installed();
        let missing: Vec<_> = shell
            .installed
            .iter()
            .filter(|a| a.icon.is_none())
            .map(|a| &a.id)
            .collect();
        eprintln!("{} launchers, missing {missing:?}", shell.installed.len());
        let task = window(
            &std::env::var("TEST_CLASS").unwrap(),
            &std::env::var("TEST_TITLE").unwrap(),
        );
        let expected = shell
            .installed
            .iter()
            .find(|a| a.name == task.title)
            .unwrap()
            .icon
            .as_deref()
            .unwrap();
        assert_eq!(shell.task_artwork(&task).unwrap(), expected);
    }
}
