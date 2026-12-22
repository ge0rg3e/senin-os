mod devices;
mod keys;
use super::{Action, Control, Image, Point, Rectangle, Shell, Size, INSET};
pub(crate) use devices::Change;
pub(super) use keys::MediaKeys;
use senin_audio as mixer;
mod model;
pub(crate) use model::Quick;
const ROW: i32 = 44;
const HEADER: i32 = 89;

const APP_ROW: i32 = 36;
const APP_HEADER: i32 = 32;
const FOOTER: i32 = 12;

struct Layout {
    start: usize,
    end: usize,
    apps: std::ops::Range<usize>,
}

impl Layout {
    fn new(total: usize, selected: usize, apps: std::ops::Range<usize>, available: i32) -> Self {
        // Reserve room for the sticky section title even when scrolling past the first app.
        let reserve = if apps.is_empty() { 0 } else { APP_HEADER };
        let count = ((available - HEADER - FOOTER - reserve) / ROW).clamp(1, 8) as usize;
        let start = selected.saturating_add(1).min(total).saturating_sub(count);
        Self {
            start,
            end: total.min(start + count),
            apps,
        }
    }

    fn title(&self) -> Option<i32> {
        let first = self.apps.start.max(self.start);
        (first < self.apps.end.min(self.end)).then_some(HEADER + (first - self.start) as i32 * ROW)
    }

    fn y(&self, row: usize) -> i32 {
        let apps = row
            .min(self.apps.end)
            .saturating_sub(self.start.max(self.apps.start));
        HEADER
            + (row - self.start) as i32 * ROW
            + if apps > 0 || self.apps.contains(&row) && row < self.end {
                APP_HEADER
            } else {
                0
            }
            - apps as i32 * (ROW - APP_ROW)
    }
}

fn volume_bounds(width: i32, y: i32, app: bool) -> Rectangle {
    let h = if app { APP_ROW } else { ROW };
    Rectangle::new((54, y).into(), (width - 66, h - 4).into())
}

fn slider(bounds: Rectangle, app: bool) -> (i32, i32) {
    if app {
        (bounds.loc.x + 10, bounds.size.w - 28)
    } else {
        (bounds.loc.x + 18, bounds.size.w - 80)
    }
}

impl Shell {
    pub(crate) fn media_key(&self, key: crate::media_keys::MediaKey) {
        if let Some(keys) = &self.media_keys {
            keys.press(key);
        }
    }

    pub(super) fn poll_media_keys(&mut self) -> bool {
        let Some(keys) = &self.media_keys else {
            return false;
        };
        let mut last = None;
        for (mic, level) in keys.updates() {
            last = Some((mic, level.volume, level.muted));
            *self.quick.devices.audio_mut(mic) = Some(level);
        }
        if let Some((mic, volume, muted)) = last {
            self.quick_image = None;
            self.dock = None;
            self.show_volume(mic, volume, muted);
            return true;
        }
        false
    }

    fn playback_icon(&self, name: &str) -> Option<senin_ui::Pixmap> {
        use super::{assets, App, BROWSER};
        let matches = |id: &str| id.eq_ignore_ascii_case(name);
        let builtin = App::ALL.into_iter().find(|app| {
            matches(app.name())
                || (*app == App::Browser
                    && BROWSER.name.split_whitespace().next().is_some_and(matches))
        });
        let tile = builtin
            .and_then(|app| assets::tile(&Action::App(app), self.browser_icon.as_deref()))
            .or_else(|| {
                self.installed
                    .iter()
                    .find(|app| {
                        matches(&app.name)
                            || matches(&app.id)
                            || app.class.as_deref().is_some_and(matches)
                    })
                    .and_then(|app| app.icon.as_deref())
            })
            .or_else(|| {
                self.tasks
                    .iter()
                    .find(|task| task.class.as_deref().is_some_and(matches))
                    .and_then(|task| task.icon.as_deref())
            })?;
        assets::tile_pixmap(tile)
    }

    pub(super) fn dragging_volume(&self) -> bool {
        matches!(
            self.pressed,
            Some(Action::Quick(Change::Volume { .. } | Change::AppVolume(_)))
        )
    }

    pub(super) fn drag_volume(&mut self, size: Size, x: f64) {
        let Some(panel) = self.quick_bounds(size) else {
            return;
        };
        let Some(Action::Quick(action)) = &self.pressed else {
            return;
        };
        let app = matches!(action, Change::AppVolume(_));
        let (left, length) = slider(volume_bounds(panel.size.w, 0, app), app);
        let fraction = (x - f64::from(panel.loc.x + left)) / f64::from(length);
        let percent = (fraction.clamp(0., 1.) * 100.).round() as u16;
        match action {
            Change::Volume { mic, .. } => self.quick.set_audio(*mic, percent),
            Change::AppVolume(name) => self.quick.change_app(name, mixer::Setting::Volume(percent)),
            _ => return,
        }
        self.quick_image = None;
    }

    fn quick_layout(&self, height: i32) -> Layout {
        Layout::new(
            self.quick.row_count(),
            self.quick.row_index(self.quick.selected),
            self.quick.device_rows()..self.quick.audio_rows(),
            height - super::HEIGHT - 22,
        )
    }

    pub(super) fn password_prompt(&self) -> bool {
        self.quick.open && self.quick.prompt.is_some()
    }

    pub(super) fn quick_bounds(&self, size: Size) -> Option<Rectangle> {
        if !self.quick.open {
            return None;
        }
        let dock = self.dock_bounds(size)?;
        let w = 390.min(size.w - 2 * INSET);
        let layout = self.quick_layout(size.h);
        let h = layout.y(layout.end) + FOOTER;
        if h > dock.loc.y - 22 {
            return None;
        }
        Some(Rectangle::new(
            (
                (dock.loc.x + dock.size.w - w - INSET).max(INSET),
                dock.loc.y - h - 12,
            )
                .into(),
            (w, h).into(),
        ))
    }

    fn quick_controls(&self, size: Size) -> Vec<Control> {
        let rows = self.quick.rows();
        let layout = self.quick_layout(self.size.h);
        rows.into_iter()
            .enumerate()
            .filter_map(|(index, (change, label))| {
                let row = self.quick.row_index(index);
                if row < layout.start || row >= layout.end {
                    return None;
                }
                let y = layout.y(row);
                let bounds = match change {
                    Change::Mute(_) => Rectangle::new((12, y).into(), (42, ROW - 4).into()),
                    Change::Volume { .. } => volume_bounds(size.w, y, false),
                    Change::AppVolume(_) => volume_bounds(size.w, y, true),
                    Change::AppMute(_) => Rectangle::new((12, y).into(), (42, APP_ROW - 4).into()),
                    _ => Rectangle::new((12, y).into(), (size.w - 24, ROW - 4).into()),
                };
                Some(Control {
                    action: Action::Quick(change),
                    label,
                    active: index == self.quick.selected,
                    bounds,
                })
            })
            .collect()
    }

    fn sound_link(&self, width: i32) -> Option<Rectangle> {
        (self.quick.session && self.quick.prompt.is_none() && width >= 320)
            .then(|| Rectangle::new((width - 143, 10).into(), (129, 30).into()))
    }

    pub(super) fn quick_at(&self, bounds: Rectangle, point: Point<f64>) -> Option<Action> {
        if self
            .sound_link(bounds.size.w)
            .is_some_and(|link| link.to_f64().contains(point - bounds.loc.to_f64()))
        {
            return Some(Action::SoundSettings);
        }
        self.quick_controls(bounds.size)
            .into_iter()
            .find(|c| c.bounds.to_f64().contains(point - bounds.loc.to_f64()))
            .map(|c| c.action)
    }

    pub(super) fn quick_scroll(&mut self, amount: f64) {
        let layout = self.quick_layout(self.size.h);
        self.quick.scroll(amount > 0., layout.end - layout.start);
        self.invalidate();
    }

    pub(super) fn paint_quick(&self, size: Size) -> Option<Image> {
        use senin_ui::{Area, Canvas, Pixmap, BG, HOVER, LINE, MUTED, SIDE, TEAL, TEXT};
        let mut c = Canvas::new(
            Pixmap::new(size.w as u32, size.h as u32)?,
            1.,
            self.menu_fonts.as_ref()?,
        );
        c.appearance(self.settings());
        let w = size.w as f32;
        let area = Area::new(0., 0., w, size.h as f32);
        c.fill(area, 18., BG);
        c.outline_alpha(area, 18., TEXT, 36);
        let link = self.sound_link(size.w);
        if let Some(b) = link {
            let a = Area::new(
                b.loc.x as f32,
                b.loc.y as f32,
                b.size.w as f32,
                b.size.h as f32,
            );
            let active = self.hover == Some(Action::SoundSettings)
                || self.pressed == Some(Action::SoundSettings);
            c.fill_alpha(a, 9., TEXT, if active { 28 } else { 12 });
            c.icon(a.x + 16., 25., 15., "sliders", TEAL);
            c.text(
                Area::new(a.x + 29., a.y, a.w - 32., a.h),
                "Sound settings",
                12.,
                TEXT,
                false,
                false,
            );
        }
        c.text(
            Area::new(
                21.,
                10.,
                w - 42. - link.map_or(0., |b| b.size.w as f32),
                29.,
            ),
            self.quick.title(),
            16.,
            TEXT,
            true,
            false,
        );
        super::icon(
            c.pixels.data_mut(),
            size.w,
            (21, 48),
            super::Icon::Network(self.network),
            self.dock_ink([179, 180, 182, 255]),
        );
        let status = Area::new(49., 43., w - 65., 28.);
        if let Some((_, secret)) = &self.quick.prompt {
            c.fill(status, 7., HOVER);
            self.quick.field.paint(
                &mut c,
                status.inset(5.),
                secret,
                "Password or Enter for saved network",
                12.,
                true,
            );
        } else {
            c.text(
                status,
                &self.quick.status(self.network),
                12.,
                MUTED,
                false,
                false,
            );
        }
        c.fill(Area::new(20., 78., w - 40., 1.), 0., LINE);
        let controls = self.quick_controls(size);
        if let Some(y) = self.quick_layout(self.size.h).title() {
            let y = y as f32;
            c.fill(Area::new(20., y, w - 40., 1.), 0., LINE);
            c.text(
                Area::new(21., y + 4., w - 42., 27.),
                "Applications",
                13.,
                TEXT,
                true,
                false,
            );
            let active = if self.quick.keyboard {
                controls
                    .iter()
                    .find(|item| item.active)
                    .map(|item| &item.action)
            } else {
                self.pressed.as_ref().or(self.hover.as_ref())
            };
            if let Some(Action::Quick(Change::AppMute(name) | Change::AppVolume(name))) = active {
                if let Some(app) = self.quick.mixer.find(name) {
                    let level = if app.muted {
                        format!("Muted ({}%)", app.volume)
                    } else {
                        format!("{}%", app.volume)
                    };
                    let amount = c.label_width(&level, 12.).ceil() + 2.;
                    let right = w - 21. - amount;
                    c.text(
                        Area::new(right, y + 4., amount, 27.),
                        &level,
                        12.,
                        MUTED,
                        false,
                        false,
                    );
                    let width = (c.label_width(name, 12.).ceil() + 2.).min(right - 140.);
                    c.text(
                        Area::new(right - 10. - width, y + 4., width, 27.),
                        name,
                        12.,
                        MUTED,
                        false,
                        false,
                    );
                }
            }
        }
        for item in controls {
            let bounds = item.bounds;
            let a = Area::new(
                bounds.loc.x as f32,
                bounds.loc.y as f32,
                bounds.size.w as f32,
                bounds.size.h as f32,
            );
            let cy = a.y + a.h / 2.;
            let focus = item.active && self.quick.keyboard;
            let highlighted = focus || self.hover.as_ref() == Some(&item.action);
            if highlighted && !matches!(item.action, Action::Quick(Change::AppVolume(_))) {
                c.fill(a, 10., HOVER);
            }
            if focus {
                c.outline_alpha(a, 10., TEXT, 84);
            }
            let Action::Quick(change) = item.action else {
                continue;
            };
            let icon = match change {
                Change::Volume { .. } | Change::AppVolume(_) => {
                    let (level, muted) = match &change {
                        Change::Volume { mic, percent } => (
                            *percent,
                            self.quick.devices.audio(*mic).is_some_and(|l| l.muted),
                        ),
                        Change::AppVolume(name) => {
                            let app = self.quick.mixer.find(name)?;
                            (app.volume, app.muted)
                        }
                        _ => unreachable!(),
                    };
                    let app = matches!(change, Change::AppVolume(_));
                    let (left, length) = slider(bounds, app);
                    let x = left as f32;
                    let width = length.max(1) as f32;
                    let fill = width * level.min(100) as f32 / 100.;
                    let ink = if muted { MUTED } else { TEAL };
                    if app {
                        c.fill_alpha(
                            Area::new(x, cy - 2., width, 4.),
                            2.,
                            TEXT,
                            if highlighted { 58 } else { 36 },
                        );
                        if fill > 0. {
                            c.fill(Area::new(x, cy - 2., fill, 4.), 2., ink);
                        }
                        let r = if highlighted { 6. } else { 5. };
                        c.fill(Area::new(x + fill - 10., cy - 10., 20., 20.), 10., SIDE);
                        c.outline_alpha(
                            Area::new(x + fill - 10., cy - 10., 20., 20.),
                            10.,
                            TEXT,
                            30,
                        );
                        c.fill(Area::new(x + fill - r, cy - r, r * 2., r * 2.), r, ink);
                        continue;
                    }
                    let track = Area::new(x, cy - 2.5, width, 5.);
                    if highlighted {
                        c.fill_alpha(track, 2.5, TEXT, 42);
                    } else {
                        c.fill(track, 2.5, HOVER);
                    }
                    if fill > 0. {
                        c.fill(Area::new(x, cy - 2.5, fill, 5.), 2.5, ink);
                    }
                    c.fill(Area::new(x + fill - 7., cy - 7., 14., 14.), 7., ink);
                    c.text(
                        Area::new(w - 69., a.y, 52., a.h),
                        &item.label,
                        12.,
                        TEXT,
                        false,
                        true,
                    );
                    continue;
                }
                Change::AppMute(ref name) => {
                    let app = self.quick.mixer.find(name)?;
                    if let Some(icon) = &app.icon {
                        c.photo(Area::new(21., cy - 12., 24., 24.), icon);
                    } else if let Some(icon) = self.playback_icon(name) {
                        c.photo(Area::new(21., cy - 12., 24., 24.), &icon);
                    } else {
                        c.fill_alpha(Area::new(22., cy - 11., 22., 22.), 7., TEAL, 38);
                        let initial = name
                            .chars()
                            .next()
                            .unwrap_or('?')
                            .to_uppercase()
                            .to_string();
                        c.text(
                            Area::new(22., cy - 11., 22., 22.),
                            &initial,
                            12.,
                            TEAL,
                            true,
                            true,
                        );
                    }
                    if app.muted {
                        c.fill(Area::new(35., cy + 1., 14., 14.), 7., BG);
                        c.icon(42., cy + 8., 11., "close", TEXT);
                    }
                    continue;
                }
                Change::Mute(mic) => {
                    let muted = self.quick.devices.audio(mic).is_some_and(|l| l.muted);
                    c.icon(
                        a.x + 21.,
                        cy,
                        20.,
                        if mic { "mic" } else { "vol" },
                        if muted { MUTED } else { TEXT },
                    );
                    if muted {
                        c.icon(a.x + 30., cy, 12., "close", TEXT);
                    }
                    continue;
                }
                Change::Brightness(_) => "sun",
                Change::Radio(_) | Change::Connect(_) => "wifi",
                Change::Refresh | Change::Load => "restart",
            };
            c.icon(33., cy, 18., icon, MUTED);
            let (mut label, value) = item.label.split_once("    ").unwrap_or((&item.label, ""));
            let on = match change {
                Change::Radio(enable) => {
                    label = "Wi-Fi";
                    Some(!enable)
                }
                _ => None,
            };
            if let Some(on) = on {
                c.fill(
                    Area::new(w - 62., cy - 10., 36., 20.),
                    10.,
                    if on { TEAL } else { HOVER },
                );
                c.fill(
                    Area::new(w - if on { 45. } else { 59. }, cy - 7., 14., 14.),
                    7.,
                    if on { SIDE } else { TEXT },
                );
            }
            if !value.is_empty() {
                let width = c.label_width(value, 12.).ceil() + 5.;
                c.text(
                    Area::new(w - 25. - width, a.y, width, a.h),
                    value,
                    12.,
                    MUTED,
                    false,
                    false,
                );
            }
            c.text(
                Area::new(
                    54.,
                    a.y,
                    w - if on.is_some() || !value.is_empty() {
                        143.
                    } else {
                        79.
                    },
                    a.h,
                ),
                label,
                13.,
                TEXT,
                false,
                false,
            );
        }
        Some(super::start::image(size, c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applications_header_only_takes_space_above_visible_streams() {
        let layout = Layout::new(5, 0, 2..4, 800);
        assert_eq!(layout.title(), Some(HEADER + 2 * ROW));
        assert_eq!(layout.y(2), HEADER + 2 * ROW + APP_HEADER);
        assert_eq!(layout.y(4), layout.y(2) + 2 * APP_ROW);
        assert_eq!(layout.y(layout.end), layout.y(4) + ROW);
        let empty = Layout::new(2, 9, 2..2, 800);
        assert_eq!(empty.title(), None);
        assert_eq!(empty.y(empty.end), HEADER + 2 * ROW);
    }

    #[test]
    fn heading_follows_scrolled_apps_and_leaves_network_rows_alone() {
        let available = HEADER + APP_HEADER + FOOTER + 3 * ROW;
        let apps = Layout::new(11, 7, 2..8, available);
        assert_eq!(apps.start, 5);
        assert_eq!(apps.title(), Some(HEADER));
        assert_eq!(apps.y(apps.start), HEADER + APP_HEADER);
        assert_eq!(apps.y(apps.end), HEADER + APP_HEADER + 3 * APP_ROW);
        let network = Layout::new(11, 10, 2..8, available);
        assert_eq!(network.title(), None);
        assert_eq!(network.y(network.end), HEADER + 3 * ROW);
    }

    #[test]
    fn app_slider_keeps_both_endpoints_inside_the_hit_area() {
        for width in [280, 390] {
            let bounds = volume_bounds(width, HEADER, true);
            let (x, length) = slider(bounds, true);
            assert!(x - 10 >= bounds.loc.x);
            assert!(x + length + 10 <= bounds.loc.x + bounds.size.w);
            assert!(length > slider(volume_bounds(width, HEADER, false), false).1);
        }
    }
}
