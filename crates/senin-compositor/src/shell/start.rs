use super::{Action, App, Control, Image, Point, Power, PowerMenu, Rectangle, Shell, Size};
use senin_ui::{Area, Canvas, Mark, BG, HOVER, MUTED, SIDE, TEAL, TEXT};
use std::{
    os::unix::ffi::OsStringExt,
    path::PathBuf,
    sync::mpsc::{channel, Receiver},
    time::SystemTime,
};

#[derive(Clone)]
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
            let mut missing = Vec::new();
            for (i, d) in files.iter_mut().take(3).enumerate() {
                if let Some(source) = senin_files::thumbnails::Source::new(&d.path) {
                    d.thumbnail = source.cached();
                    if d.thumbnail.is_none() {
                        missing.push((i, source));
                    }
                }
            }
            // Publish all hits together before a slow video can delay them.
            for (i, source) in missing {
                if tx.send(files.clone()).is_err() {
                    return;
                }
                files[i].thumbnail = source.frame(&files[i].path);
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
const PAGE: usize = 5;
impl Shell {
    pub(super) fn start_panel(&self, size: Size) -> bool {
        size.w >= 568 && size.h >= 510
    }
    pub(super) fn start_home(&self, size: Size) -> bool {
        !self.launcher.all && self.launcher.query.is_empty() && size.w >= 568 && size.h >= 510
    }
    pub(crate) fn set_start_pin(&mut self, key: String, pinned: bool) {
        if pinned {
            if !self.preferences.current.pin_start(&key) {
                self.desktop_files
                    .notify_error("Could not pin application to Start".into());
                return;
            }
        } else {
            self.preferences
                .current
                .start_pins
                .retain(|entry| entry != &key);
        }
        self.preferences.enqueue_save();
        self.launcher.pin_page = self.pin_page();
        if self.start_home(self.size) {
            self.launcher.selected = 0;
            self.launcher.navigating = false;
        }
        self.invalidate();
    }

    fn pinned_apps(&self) -> impl Iterator<Item = (Action, String)> + '_ {
        self.preferences
            .current
            .start_pins
            .iter()
            .filter_map(|key| {
                if let Some(name) = key.strip_prefix("app:") {
                    let app = App::ALL.into_iter().find(|app| app.executable() == name)?;
                    if app == App::Browser && !self.browser_available {
                        return None;
                    }
                    return Some((Action::App(app), app.name().into()));
                }
                let id = key.strip_prefix("desktop:")?;
                let entry = self.installed.iter().find(|entry| entry.id == id)?;
                Some((Action::External(entry.path.clone()), entry.name.clone()))
            })
    }

    pub(super) fn pin_pages(&self) -> usize {
        self.pinned_apps().count().div_ceil(PAGE).max(1)
    }
    pub(super) fn pin_page(&self) -> usize {
        self.launcher.pin_page.min(self.pin_pages() - 1)
    }
    pub(super) fn home_results(&self) -> Vec<(Action, String)> {
        self.pinned_apps()
            .skip(self.pin_page() * PAGE)
            .take(PAGE)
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
            let mut recent = 0;
            for (i, (action, name)) in self.home_results().into_iter().enumerate() {
                let i = i as i32;
                if !matches!(action, Action::OpenPath(..)) {
                    add(action, name, 18 + i * 105, 103, 93, 78)
                } else {
                    add(action, name, 14, 229 + recent * 46, 520, 45);
                    recent += 1;
                }
            }
            let page = self.pin_page();
            if page > 0 {
                add(Action::StartPage(page - 1), "left".into(), 330, 69, 30, 31);
            }
            if page + 1 < self.pin_pages() {
                add(Action::StartPage(page + 1), "right".into(), 412, 69, 30, 31);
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
            (
                PowerMenu::WIDTH,
                12 + (2 + Power::SYSTEM.len() as i32) * PowerMenu::ROW,
            )
        };
        Some(Rectangle::new(
            (panel.loc.x + 534 - w, panel.loc.y + 382 - h).into(),
            (w, h).into(),
        ))
    }
    fn power_rows(&self) -> Vec<(Action, String, &'static str, bool)> {
        if let Some(power) = self.power.confirmation {
            return vec![
                (
                    Action::Power(power),
                    if power == Power::Suspend && self.locker.is_none() && !self.direct_lock {
                        "Suspend without locking?".into()
                    } else {
                        format!("Confirm {}", power.label().to_lowercase())
                    },
                    power.icon(),
                    true,
                ),
                (Action::PowerMenu, "Cancel".into(), "close", true),
            ];
        }
        [Power::Logout, Power::SignOut]
            .into_iter()
            .chain(Power::SYSTEM)
            .map(|power| {
                (
                    Action::Power(power),
                    power.label().into(),
                    power.icon(),
                    self.power.options.contains(&power),
                )
            })
            .collect()
    }
    pub(super) fn power_at(&self, bounds: Rectangle, point: Point<f64>) -> Option<Action> {
        let local = point - bounds.loc.to_f64();
        if !(6. ..f64::from(bounds.size.w - 6)).contains(&local.x)
            || !(6. ..f64::from(bounds.size.h - 6)).contains(&local.y)
        {
            return None;
        }
        let index = ((local.y - 6.) / f64::from(PowerMenu::ROW)) as usize;
        let (action, _, _, enabled) = self.power_rows().into_iter().nth(index)?;
        enabled.then_some(action)
    }
    pub(super) fn power_popup_image(&self, size: Size) -> Option<Image> {
        let mut c = Canvas::new(
            tiny_skia::Pixmap::new(size.w as u32, size.h as u32)?,
            1.,
            self.menu_fonts.as_ref()?,
        );
        c.appearance(self.settings());
        let area = Area::new(0., 0., size.w as f32, size.h as f32);
        let rows = self.power_rows();
        PowerMenu::paint(
            &mut c,
            area,
            rows.iter().map(|(action, label, icon, enabled)| {
                let active = self.hover.as_ref() == Some(action)
                    || (self.hover.is_none()
                        && self.power.focus.map(Action::Power).as_ref() == Some(action));
                (label.as_str(), *icon, *enabled, active)
            }),
        );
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
            if self.pin_pages() > 1 {
                c.text(
                    Area::new(360., 69., 52., 31.),
                    &format!("{} / {}", self.pin_page() + 1, self.pin_pages()),
                    11.,
                    MUTED,
                    false,
                    true,
                );
            } else if self.pinned_apps().next().is_none() {
                c.text(
                    Area::new(22., 110., 490., 50.),
                    "Right-click an app in All apps to pin it here",
                    13.,
                    MUTED,
                    false,
                    false,
                );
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
            c.avatar(avatar, TEAL);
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
        let mut recent = self.recent.docs.iter();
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
                            App::Calendar => Some(Mark::Calendar),
                            App::Calculator => Some(Mark::Calculator),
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
            } else if matches!(item.action, Action::StartPage(_)) {
                c.icon(cx, 85., 14., &item.label, MUTED);
            } else if home
                && a.y < 379.
                && matches!(item.action, Action::App(_) | Action::External(_))
            {
                if let Some(icon) = self
                    .artwork(&item.action)
                    .and_then(super::assets::tile_pixmap)
                {
                    c.photo(Area::new(cx - 19.5, 111., 39., 39.), &icon);
                } else {
                    c.icon(cx, 130., 32., "apps", MUTED);
                }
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
                let d = recent.next()?;
                let y = a.y;
                let thumb = Area::new(23., y + 9., 33., 28.);
                if let Some(photo) = &d.thumbnail {
                    c.photo_rounded(thumb, photo, 5.);
                } else {
                    let icon = senin_files::icons::FileIcon::for_path(&d.path, false);
                    c.photo(
                        Area::new(thumb.x + 1., y + 7., 32., 32.),
                        icon.image(senin_files::icons::IconSize::Small).rgba(),
                    );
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
