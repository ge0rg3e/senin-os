mod devices;
mod mixer;
use super::{Action, Control, Image, Point, Rectangle, Shell, Size, INSET};
pub(crate) use devices::Change;
mod model;
pub(super) use model::Quick;
const ROW: i32 = 44;
const HEADER: i32 = 89;

fn volume_bounds(width: i32, y: i32, app: bool) -> Rectangle {
    let x = if app { (width / 3).min(134) } else { 54 };
    Rectangle::new((x, y).into(), (width - x - 12, ROW - 4).into())
}

fn slider(bounds: Rectangle) -> (i32, i32) {
    (bounds.loc.x + 18, bounds.size.w - 80)
}

impl Shell {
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
        let (left, length) = slider(volume_bounds(
            panel.size.w,
            0,
            matches!(action, Change::AppVolume(_)),
        ));
        let fraction = (x - f64::from(panel.loc.x + left)) / f64::from(length);
        let percent = (fraction.clamp(0., 1.) * 100.).round() as u16;
        match action {
            Change::Volume { mic, .. } => self.quick.set_audio(*mic, percent),
            Change::AppVolume(name) => self.quick.change_app(name, mixer::Setting::Volume(percent)),
            _ => return,
        }
        self.quick_image = None;
    }

    pub(super) fn quick_bounds(&self, size: Size) -> Option<Rectangle> {
        if !self.quick.open {
            return None;
        }
        let dock = self.dock_bounds(size)?;
        let w = 390.min(size.w - 2 * INSET);
        let capacity = ((dock.loc.y - 22 - HEADER - 12) / ROW).min(8);
        let h = HEADER + ROW * (self.quick.row_count() as i32).min(capacity) + 12;
        if capacity < 1 {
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
        let count = ((size.h - HEADER - 12) / ROW) as usize;
        let start = self
            .quick
            .row_index(self.quick.selected)
            .saturating_add(1)
            .saturating_sub(count);
        rows.into_iter()
            .enumerate()
            .filter_map(|(index, (change, label))| {
                let row = self.quick.row_index(index);
                if row < start || row >= start + count {
                    return None;
                }
                let y = HEADER + (row - start) as i32 * ROW;
                let bounds = match change {
                    Change::Mute(_) => Rectangle::new((12, y).into(), (42, ROW - 4).into()),
                    Change::Volume { .. } => volume_bounds(size.w, y, false),
                    Change::AppVolume(_) => volume_bounds(size.w, y, true),
                    Change::AppMute(_) => Rectangle::new(
                        (12, y).into(),
                        (volume_bounds(size.w, y, true).loc.x - 12, ROW - 4).into(),
                    ),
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

    pub(super) fn quick_at(&self, bounds: Rectangle, point: Point<f64>) -> Option<Action> {
        self.quick_controls(bounds.size)
            .into_iter()
            .find(|c| c.bounds.to_f64().contains(point - bounds.loc.to_f64()))
            .map(|c| c.action)
    }

    pub(super) fn quick_scroll(&mut self, amount: f64) {
        if let Some(bounds) = self.quick_bounds(self.size) {
            self.quick
                .scroll(amount > 0., ((bounds.size.h - HEADER - 12) / ROW) as usize);
        }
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
        c.text(
            Area::new(21., 10., w - 42., 29.),
            self.quick.title(),
            16.,
            TEXT,
            true,
            false,
        );
        c.icon(
            30.,
            57.,
            17.,
            if self.quick.devices.wifi.is_some() {
                "wifi"
            } else {
                "desk"
            },
            MUTED,
        );
        c.text(
            Area::new(49., 43., w - 65., 28.),
            &self.quick.status(self.network_connected),
            12.,
            MUTED,
            false,
            false,
        );
        c.fill(Area::new(20., 78., w - 40., 1.), 0., LINE);
        for item in self.quick_controls(size) {
            let bounds = item.bounds;
            let a = Area::new(
                bounds.loc.x as f32,
                bounds.loc.y as f32,
                bounds.size.w as f32,
                bounds.size.h as f32,
            );
            let cy = a.y + 20.;
            let focus = item.active && self.quick.keyboard;
            let highlighted = focus || self.hover.as_ref() == Some(&item.action);
            if highlighted {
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
                    let (left, length) = slider(bounds);
                    let x = left as f32;
                    let width = length.max(1) as f32;
                    let fill = width * level.min(100) as f32 / 100.;
                    let ink = if muted { MUTED } else { TEAL };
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
                    let color = if app.muted { MUTED } else { TEXT };
                    if self.quick.mixer.apps.first() == Some(app) && a.y > HEADER as f32 {
                        c.fill(Area::new(20., a.y - 2., w - 40., 1.), 0., LINE);
                    }
                    if let Some(icon) = self.playback_icon(name) {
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
                    c.text(
                        Area::new(49., a.y, a.w - 39., a.h),
                        name,
                        12.,
                        color,
                        false,
                        false,
                    );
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
                Change::Output(_) => "vol",
                Change::Brightness(_) => "sun",
                Change::Radio(_) | Change::Connect(_) => "wifi",
                Change::Lock => "lock",
                Change::LockTimeout => "time",
                Change::SleepTimeout => "moon",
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
