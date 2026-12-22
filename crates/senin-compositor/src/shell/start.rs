use super::{Action, App, Control, Image, Point, Power, Rectangle, Shell, Size};
use senin_ui::{Area, Canvas, Mark, BG, HOVER, MUTED, SIDE, TEAL, TEXT};
use std::{
    os::unix::ffi::OsStringExt,
    path::PathBuf,
    sync::mpsc::{channel, Receiver},
    time::SystemTime,
};

struct Document {
    path: PathBuf,
    opened: SystemTime,
    thumbnail: Option<tiny_skia::Pixmap>,
}
impl Document {
    fn action(&self) -> (Action, String) {
        let app = if senin_files::media_kind(&self.path).is_some() {
            App::Media
        } else {
            App::Editor
        };
        (
            Action::OpenPath(app, self.path.clone()),
            self.path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
        )
    }
}
#[derive(Default)]
pub(super) struct Recent {
    docs: Vec<Document>,
    pending: Option<Receiver<Vec<Document>>>,
}
impl Recent {
    pub(super) fn refresh(&mut self) {
        if self.pending.is_some() {
            return;
        }
        let Some(dir) = senin_ui::recent_dir() else {
            return;
        };
        let (tx, rx) = channel();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let mut files: Vec<_> = dir
                .read_dir()
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.file_name().len() == 16)
                .filter_map(|e| {
                    let opened = e.metadata().ok()?.modified().ok()?;
                    let path =
                        PathBuf::from(std::ffi::OsString::from_vec(std::fs::read(e.path()).ok()?));
                    (path.is_absolute() && path.is_file()).then_some(Document {
                        path,
                        opened,
                        thumbnail: None,
                    })
                })
                .collect();
            files.sort_by_key(|e| std::cmp::Reverse(e.opened));
            if tx
                .send(
                    files
                        .iter()
                        .map(|d| Document {
                            path: d.path.clone(),
                            opened: d.opened,
                            thumbnail: None,
                        })
                        .collect(),
                )
                .is_err()
            {
                return;
            }
            for d in files.iter_mut().take(3) {
                if senin_files::media_kind(&d.path).is_some() {
                    d.thumbnail = senin_ui::thumbnail(&d.path, 76, 48);
                }
            }
            let _ = tx.send(files);
        });
    }
    pub(super) fn poll(&mut self) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        match rx.try_recv() {
            Ok(items) => {
                self.docs = items;
                true
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.pending = None;
                false
            }
            _ => false,
        }
    }
    pub(super) fn matches(&self, q: &str) -> Vec<(Action, String)> {
        self.docs
            .iter()
            .map(Document::action)
            .filter(|(_, name)| name.to_lowercase().contains(q))
            .collect()
    }
}
pub(crate) fn image(size: Size, canvas: Canvas<'_>) -> Image {
    let mut data = canvas.pixels.take();
    for px in data.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Image::new(size, data)
}
pub(super) fn age(minutes: u64) -> String {
    match minutes {
        0 => "Now".into(),
        1..=59 => format!("{minutes} min ago"),
        60..=1439 => format!("{} h ago", minutes / 60),
        1440..=2879 => "Yesterday".into(),
        _ => format!("{} days ago", minutes / 1440),
    }
}
pub(super) fn panel(c: &mut Canvas<'_>, w: f32, h: f32, split: f32) {
    let a = Area::new(0., 0., w, h);
    c.fill(a, 18., SIDE);
    c.fill(Area::new(0., 0., w, split), 18., BG);
    c.fill(Area::new(0., split - 18., w, 18.), 0., BG);
    c.fill(Area::new(0., split, w, 1.), 0., 0x343537);
    c.outline_alpha(a, 18., 0xffffff, 34);
}
const PINNED: [App; 5] = [
    App::Files,
    App::Terminal,
    App::Editor,
    App::Media,
    App::Settings,
];
impl Shell {
    pub(super) fn start_panel(&self, size: Size) -> bool {
        size.w >= 568 && size.h >= 510
    }
    pub(super) fn start_home(&self, size: Size) -> bool {
        !self.launcher.all && self.launcher.query.is_empty() && size.w >= 568 && size.h >= 510
    }
    pub(super) fn home_results(&self) -> Vec<(Action, String)> {
        PINNED
            .into_iter()
            .map(|app| (Action::App(app), app.name().into()))
            .chain(self.recent.docs.iter().take(3).map(Document::action))
            .collect()
    }
    pub(super) fn home_controls(&self, _panel: Size) -> Vec<Control> {
        let mut items = Vec::new();
        let mut add = |action, label, x, y, w, h| {
            items.push(Control {
                action,
                label,
                bounds: Rectangle::new((x, y).into(), (w, h).into()),
                active: false,
            })
        };
        if !self.start_home(self.size) {
            let query = !self.launcher.query.is_empty();
            let first = self.launcher.list_offset;
            for (i, (action, name)) in self
                .results()
                .into_iter()
                .skip(first)
                .take(super::launcher::Launcher::LIST_ROWS)
                .enumerate()
            {
                add(action, name, 16, 101 + i as i32 * 45, 516, 44);
            }
            if query {
                add(Action::AllApps, "Clear".into(), 486, 22, 38, 32);
            } else {
                add(Action::AllApps, "Back".into(), 454, 69, 76, 31);
            }
        } else {
            for (i, (action, name)) in self.home_results().into_iter().enumerate() {
                let i = i as i32;
                if i < 5 {
                    add(action, name, 18 + i * 105, 103, 93, 78)
                } else {
                    add(action, name, 14, 229 + (i - 5) * 46, 520, 45)
                }
            }
            add(Action::AllApps, "All apps".into(), 454, 69, 76, 31);
        }
        {
            let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
            for (x, name, action) in [
                (
                    380,
                    "folder",
                    Action::OpenPath(App::Files, home.join("Documents")),
                ),
                (
                    420,
                    "down",
                    Action::OpenPath(App::Files, home.join("Downloads")),
                ),
                (460, "sliders", Action::App(App::Settings)),
                (516, "power", Action::PowerMenu),
            ] {
                add(action, name.into(), x - 17, 390, 34, 34);
            }
        }
        items
    }
    pub(super) fn power_popup_open(&self) -> bool {
        self.launcher.open && self.start_panel(self.size) && self.launcher.power_menu
    }
    pub(super) fn power_popup_bounds(&self) -> Option<Rectangle> {
        if !self.power_popup_open() {
            return None;
        }
        let panel = self.panel_bounds(self.size)?;
        let (w, h) = if self.power.confirmation.is_some() {
            (246, 80)
        } else {
            (175, 12 + self.power.options.len() as i32 * 34)
        };
        Some(Rectangle::new(
            (panel.loc.x + 534 - w, panel.loc.y + 382 - h).into(),
            (w, h).into(),
        ))
    }
    fn power_rows(&self) -> Vec<(Action, String, &'static str, bool)> {
        let icon = |power| match power {
            Power::Logout => "lock",
            Power::SignOut => "signout",
            Power::Suspend => "moon",
            Power::Restart => "restart",
            Power::Shutdown => "power",
        };
        if let Some(power) = self.power.confirmation {
            return vec![
                (
                    Action::Power(power),
                    if power == Power::Suspend && self.locker.is_none() {
                        "Suspend without locking?".into()
                    } else {
                        format!("Confirm {}", power.label().to_lowercase())
                    },
                    icon(power),
                    true,
                ),
                (Action::PowerMenu, "Cancel".into(), "close", true),
            ];
        }
        [
            Power::Logout,
            Power::SignOut,
            Power::Suspend,
            Power::Restart,
            Power::Shutdown,
        ]
        .into_iter()
        .map(|power| {
            (
                Action::Power(power),
                power.label().into(),
                icon(power),
                self.power.options.contains(&power),
            )
        })
        .collect()
    }
    pub(super) fn power_at(&self, bounds: Rectangle, point: Point<f64>) -> Option<Action> {
        let local = point - bounds.loc.to_f64();
        self.power_rows()
            .into_iter()
            .enumerate()
            .find(|(i, (_, _, _, enabled))| {
                *enabled
                    && local.x >= 6.
                    && local.x < f64::from(bounds.size.w - 6)
                    && (6. + *i as f64 * 34. ..40. + *i as f64 * 34.).contains(&local.y)
            })
            .map(|(_, row)| row.0)
    }
    pub(super) fn power_popup_image(&self, size: Size) -> Option<Image> {
        let mut c = Canvas::new(
            tiny_skia::Pixmap::new(size.w as u32, size.h as u32)?,
            1.,
            self.menu_fonts.as_ref()?,
        );
        c.appearance(self.settings());
        let area = Area::new(0., 0., size.w as f32, size.h as f32);
        c.fill(area, 13., SIDE);
        c.outline_alpha(area, 13., 0xffffff, 38);
        for (i, (action, label, icon, enabled)) in self.power_rows().into_iter().enumerate() {
            let row = Area::new(6., 6. + i as f32 * 34., area.w - 12., 34.);
            let active = self.hover.as_ref() == Some(&action)
                || (self.hover.is_none() && self.power.focus.map(Action::Power) == Some(action));
            if active && enabled {
                c.fill(row, 8., HOVER);
            }
            let color = if enabled { TEXT } else { 0x848589 };
            c.icon(24., row.y + 17., 17., icon, color);
            c.text(
                Area::new(45., row.y, area.w - 54., 34.),
                &label,
                13.,
                color,
                false,
                false,
            );
        }
        Some(image(size, c))
    }

    pub(super) fn start_image(&self, size: Size, controls: &[Control]) -> Option<Image> {
        let mut c = Canvas::new(
            tiny_skia::Pixmap::new(548, 435)?,
            1.,
            self.menu_fonts.as_ref()?,
        );
        c.appearance(self.settings());
        panel(&mut c, 548., 435., 379.);
        let field = Area::new(18., 18., 512., 39.);
        c.fill(field, 11., HOVER);
        c.outline_alpha(field, 11., TEAL, 155);
        c.icon(40., 38., 18., "search", TEAL);
        self.launcher.field.paint(
            &mut c,
            Area::new(62., 18., 412., 39.),
            &self.launcher.query,
            "Search apps, files and settings",
            13.,
            !self.launcher.navigating && !self.launcher.power_menu,
        );
        let home = self.start_home(self.size);
        let query = !self.launcher.query.is_empty();
        if !query {
            let esc = Area::new(490., 28., 27., 19.);
            c.outline_alpha(esc, 5., 0xffffff, 45);
            c.text(esc, "Esc", 10., MUTED, false, true);
        }
        if !home {
            c.text(
                Area::new(22., 70., 240., 30.),
                if query { "Results" } else { "All apps" },
                13.,
                TEXT,
                true,
                false,
            );
            if controls.first().is_none_or(|b| b.action == Action::AllApps) {
                c.text(
                    Area::new(22., 112., 440., 34.),
                    "No matches found",
                    13.,
                    MUTED,
                    false,
                    false,
                );
            }
        } else {
            for (y, s) in [(70., "Pinned"), (195., "Recent files")] {
                c.text(Area::new(22., y, 220., 30.), s, 13., TEXT, true, false);
            }
            if self.recent.docs.is_empty() {
                c.text(
                    Area::new(22., 230., 480., 36.),
                    "No recent files",
                    13.,
                    MUTED,
                    false,
                    false,
                );
            }
        }
        {
            let mut name = std::env::var("USER").unwrap_or_else(|_| "Senin".into());
            if let Some(ch) = name.get_mut(0..1) {
                ch.make_ascii_uppercase();
            }
            let avatar = Area::new(21., 393., 29., 29.);
            c.fill(avatar, 15., 0x463b2d);
            c.text(
                avatar,
                &name.chars().take(1).collect::<String>(),
                12.,
                TEAL,
                true,
                true,
            );
            c.text(
                Area::new(60., 390., 240., 34.),
                &name,
                12.,
                TEXT,
                true,
                false,
            );
            c.fill(Area::new(487., 398., 1., 18.), 0., 0x343537);
        }
        for (i, item) in controls.iter().enumerate() {
            let b = item.bounds;
            let a = Area::new(
                b.loc.x as f32,
                b.loc.y as f32,
                b.size.w as f32,
                b.size.h as f32,
            );
            let cx = a.x + a.w / 2.;
            if self.hover.as_ref() == Some(&item.action)
                || item.active
                || (self.launcher.navigating || (query && self.hover.is_none()))
                    && a.y < 379.
                    && item.action != Action::AllApps
                    && self.launcher.selected
                        == i + if home { 0 } else { self.launcher.list_offset }
            {
                c.fill(a, 10., HOVER);
            }
            if !home && a.y < 379. {
                if item.action == Action::AllApps {
                    if query {
                        c.icon(cx, 38., 16., "close", MUTED);
                    } else {
                        c.icon(469., 85., 14., "left", MUTED);
                        c.text(a, "Back", 12., TEXT, false, true);
                    }
                } else {
                    let mark = match &item.action {
                        Action::DesktopUpdates => Some(Mark::Settings),
                        Action::App(app) | Action::OpenPath(app, _) => match app {
                            App::Files => Some(Mark::Files),
                            App::Terminal => Some(Mark::Terminal),
                            App::Settings => Some(Mark::Settings),
                            App::Software => Some(Mark::Software),
                            App::TaskManager => Some(Mark::TaskManager),
                            App::Media => Some(Mark::Media),
                            App::Editor => Some(Mark::Editor),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(mark) = mark {
                        c.photo(Area::new(26., a.y + 8., 28., 28.), mark.image());
                    } else if let Some(icon) = self
                        .artwork(&item.action)
                        .and_then(super::assets::tile_pixmap)
                    {
                        c.photo(Area::new(27., a.y + 9., 26., 26.), &icon);
                    } else {
                        c.icon(40., a.y + 22., 20., "apps", MUTED);
                    }
                    c.text(
                        Area::new(68., a.y, 330., 44.),
                        &item.label,
                        13.,
                        TEXT,
                        false,
                        false,
                    );
                    let kind = match &item.action {
                        Action::DesktopUpdates => "Settings",
                        Action::OpenPath(App::Files, _) => "Folder",
                        Action::OpenPath(_, _) => "File",
                        _ => "Application",
                    };
                    c.text(
                        Area::new(435., a.y, 90., 44.),
                        kind,
                        11.,
                        MUTED,
                        false,
                        true,
                    );
                }
            } else if home && i < 5 {
                let mark = [
                    Mark::Files,
                    Mark::Terminal,
                    Mark::Editor,
                    Mark::Media,
                    Mark::Settings,
                ][i];
                c.photo(Area::new(cx - 19.5, 111., 39., 39.), mark.image());
                c.text(
                    Area::new(a.x, 153., a.w, 25.),
                    &item.label,
                    12.5,
                    TEXT,
                    false,
                    true,
                );
            } else if a.y >= 379. {
                if matches!(item.action, Action::Power(_)) {
                    c.text(a, &item.label, 11., TEXT, false, true)
                } else {
                    c.icon(cx, 407., 16., &item.label, MUTED)
                }
            } else if item.action == Action::AllApps {
                c.text(
                    Area::new(a.x - 6., a.y, a.w, a.h),
                    "All apps",
                    12.,
                    MUTED,
                    false,
                    true,
                );
                c.icon(519., 85., 13., "right", MUTED);
            } else {
                let d = &self.recent.docs[i - 5];
                let y = a.y;
                let thumb = Area::new(23., y + 9., 33., 28.);
                if let Some(photo) = &d.thumbnail {
                    c.photo_rounded(thumb, photo, 5.);
                } else {
                    let icon = senin_files::icons::FileIcon::for_path(&d.path, false);
                    if icon == senin_files::icons::FileIcon::Document {
                        c.icon(
                            thumb.x + thumb.w / 2.,
                            thumb.y + thumb.h / 2.,
                            24.,
                            "doc",
                            MUTED,
                        );
                    } else {
                        c.photo(
                            thumb,
                            icon.image(senin_files::icons::IconSize::Small).rgba(),
                        );
                    }
                }
                c.text(
                    Area::new(68., y + 4., 335., 20.),
                    &item.label,
                    12.5,
                    TEXT,
                    false,
                    false,
                );
                let parent = d
                    .path
                    .parent()?
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                c.text(
                    Area::new(68., y + 23., 335., 17.),
                    &parent,
                    11.5,
                    MUTED,
                    false,
                    false,
                );
                let time = age(d.opened.elapsed().unwrap_or_default().as_secs() / 60);
                c.text(
                    Area::new(522. - time.chars().count() as f32 * 6., y, 90., 45.),
                    &time,
                    11.5,
                    MUTED,
                    false,
                    false,
                );
            }
        }
        Some(image(size, c))
    }
}
