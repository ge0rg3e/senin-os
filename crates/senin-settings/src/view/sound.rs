use super::{section_heading, App, Area, Canvas, Choice, Layout, Palette, Target};
use senin_audio::{Channel, Direction};

const INLINE: f32 = 58.;
const HEADER: f32 = 29.;
const DEVICE: f32 = 112.;
const GAP: f32 = 14.;
const APPS: f32 = 2. * (HEADER + DEVICE + GAP);
const DIRECTIONS: [Direction; 2] = [Direction::Output, Direction::Input];

fn app_height(width: f32) -> f32 {
    if width < 396. {
        94.
    } else {
        INLINE
    }
}

pub(super) fn height(app: &App, width: f32) -> f32 {
    APPS + HEADER
        + if app.mixer.apps.is_empty() {
            64.
        } else {
            app_height(width) * app.mixer.apps.len() as f32
        }
}

fn section(card: Area, index: usize) -> Area {
    Area::new(
        card.x,
        card.y + HEADER + index as f32 * (HEADER + DEVICE + GAP),
        card.w,
        DEVICE,
    )
}

fn selector(area: Area) -> Area {
    Area::new(area.x + 5., area.y + 5., area.w - 10., 57.)
}

fn selectable(app: &App, dir: Direction) -> bool {
    app.mixer
        .devices
        .iter()
        .filter(|d| d.direction == Some(dir))
        .count()
        > usize::from(app.mixer.current(dir).is_some())
}

fn app_row(card: Area, i: usize) -> Area {
    let h = app_height(card.w);
    Area::new(card.x, card.y + APPS + HEADER + h * i as f32, card.w, h)
}

// Device controls sit below the name. Wide application rows fit everything inline.
fn levels(area: Area) -> (Area, Area, Area) {
    let inline = area.h == INLINE;
    let left = area.x
        + if inline {
            (area.w * 0.34).min(210.)
        } else {
            15.
        };
    let y = area.y + area.h - if inline { 44. } else { 43. };
    let mute = Area::new(left, y, 72., 30.);
    let percent = Area::new(area.x + area.w - 57., y, 48., 30.);
    let x = left + 91.;
    let slider = Area::new(x, y, (percent.x - x - 13.).max(1.), 30.);
    (mute, slider, percent)
}

pub(super) fn controls(app: &App, card: Area, controls: &mut Vec<(Target, Area)>) {
    let add = |controls: &mut Vec<_>, d: &Channel, area| {
        let (mute, slider, _) = levels(area);
        controls.push((Target::Mute(d.id), mute));
        controls.push((Target::Volume(d.id), slider));
    };
    for (index, dir) in DIRECTIONS.into_iter().enumerate() {
        let area = section(card, index);
        if selectable(app, dir) {
            controls.push((Target::Select(Choice::Device(dir)), selector(area)));
        }
        if let Some(d) = app.mixer.current(dir) {
            add(controls, d, area);
        }
    }
    for (i, d) in app.mixer.apps.iter().enumerate() {
        add(controls, d, app_row(card, i));
    }
}

struct Painter<'a, 'b> {
    c: &'a mut Canvas<'b>,
    app: &'a App,
    p: &'a Palette,
    hover: Option<Target>,
}

impl Painter<'_, '_> {
    fn card(&mut self, area: Area) {
        self.c.fill(area, 14., self.p.card);
        self.c.outline_alpha(area, 14., self.p.text, 21);
    }

    fn highlight(&mut self, target: Target, area: Area) {
        if self.hover == Some(target) {
            self.c.fill_alpha(area, 9., self.p.text, 16);
        }
        if self.app.focus == Some(target) {
            self.c.outline_alpha(area, 9., self.p.blue, 220);
        }
    }

    fn device(&mut self, area: Area, dir: Direction) {
        let p = self.p;
        let row = selector(area);
        let target = Target::Select(Choice::Device(dir));
        let current = self.app.mixer.current(dir);
        let choose = selectable(self.app, dir);
        self.card(area);
        let cy = row.y + row.h * 0.5;
        if choose {
            self.highlight(target, row);
            let open = self.app.focus == Some(target) && self.app.menu.is_some();
            self.c.icon(
                row.x + row.w - 20.,
                cy,
                17.,
                if open { "chevup" } else { "chevdown" },
                p.muted,
            );
        }
        let cx = row.x + 29.;
        self.c
            .fill_alpha(Area::new(cx - 19., cy - 19., 38., 38.), 11., p.blue, 28);
        self.c.icon(
            cx,
            cy,
            21.,
            if dir == Direction::Output {
                "vol"
            } else {
                "mic"
            },
            p.blue,
        );
        let title = |offset| {
            Area::new(
                row.x + 60.,
                cy + offset,
                (row.w - if choose { 98. } else { 69. }).max(0.),
                21.,
            )
        };
        if let Some(d) = current {
            self.c.text(title(-20.), &d.name, 13.5, p.text, true, false);
            self.c
                .text(title(0.), &d.detail, 12., p.muted, false, false);
            self.levels(area, d);
        } else {
            let text = if !self.app.mixer.loaded {
                "Finding devices…"
            } else if choose {
                "Choose a device"
            } else if dir == Direction::Output {
                "No output device"
            } else {
                "No input device"
            };
            self.c.text(title(-10.), text, 13., p.text, true, false);
            if self.app.mixer.loaded {
                self.c.text(
                    Area::new(area.x + 16., area.y + 62., area.w - 32., 38.),
                    if choose {
                        "Select a default device above."
                    } else {
                        "Connect a device to adjust its volume."
                    },
                    12.,
                    p.muted,
                    false,
                    false,
                );
            }
        }
    }

    fn levels(&mut self, area: Area, d: &Channel) {
        let p = self.p;
        let (mute, slider, percent) = levels(area);
        self.c.fill_alpha(
            mute,
            9.,
            if d.muted { p.blue } else { p.text },
            if d.muted { 36 } else { 11 },
        );
        self.c.outline_alpha(mute, 9., p.text, 20);
        self.highlight(Target::Mute(d.id), mute);
        self.c.text(
            mute,
            if d.muted { "Unmute" } else { "Mute" },
            12.5,
            if d.muted { p.blue } else { p.text },
            d.muted,
            true,
        );
        let t = Target::Volume(d.id);
        let active =
            self.hover == Some(t) || self.app.pressed == Some(t) || self.app.focus == Some(t);
        let color = if d.muted { p.muted } else { p.blue };
        let cy = slider.y + 15.;
        let w = slider.w * f32::from(d.volume.min(100)) / 100.;
        self.c
            .fill_alpha(Area::new(slider.x, cy - 2.5, slider.w, 5.), 2.5, p.text, 32);
        if w > 0. {
            self.c
                .fill(Area::new(slider.x, cy - 2.5, w, 5.), 2.5, color);
        }
        if active {
            self.c.fill_alpha(
                Area::new(slider.x + w - 12., cy - 12., 24., 24.),
                12.,
                color,
                48,
            );
        }
        self.c
            .fill(Area::new(slider.x + w - 7., cy - 7., 14., 14.), 7., color);
        self.c.text(
            percent,
            &format!("{}%", d.volume),
            12.5,
            if d.muted { p.muted } else { p.text },
            false,
            true,
        );
    }

    fn application(&mut self, row: Area, d: &Channel) {
        let cy = row.y + if row.h == INLINE { 29. } else { 24. };
        let end = if row.h == INLINE {
            levels(row).0.x
        } else {
            row.x + row.w
        };
        let icon = Area::new(row.x + 15., cy - 13., 26., 26.);
        if let Some(image) = &d.icon {
            self.c.photo(icon, image);
        } else {
            self.c.fill_alpha(icon, 8., self.p.blue, 32);
            self.c.icon(icon.x + 13., cy, 16., "music", self.p.blue);
        }
        self.c.text(
            Area::new(row.x + 51., cy - 14., end - row.x - 61., 28.),
            &d.name,
            13.,
            self.p.text,
            false,
            false,
        );
        self.levels(row, d);
    }
}

pub(super) fn paint(
    c: &mut Canvas,
    app: &App,
    layout: &Layout,
    p: &Palette,
    hover: Option<Target>,
) {
    let card = layout.card;
    let mut draw = Painter { c, app, p, hover };
    let heading = |y| Area::new(card.x, y, card.w, 20.);
    for (i, dir) in DIRECTIONS.into_iter().enumerate() {
        let area = section(card, i);
        section_heading(draw.c, p, heading(area.y - HEADER), dir.label());
        draw.device(area, dir);
    }
    if app.mixer.failed {
        draw.c.text(
            heading(card.y + APPS),
            "Could not apply audio change",
            12.5,
            p.blue,
            true,
            false,
        );
    } else {
        section_heading(draw.c, p, heading(card.y + APPS), "Applications");
    }
    let list = Area::new(
        card.x,
        card.y + APPS + HEADER,
        card.w,
        card.h - APPS - HEADER,
    );
    draw.card(list);
    if app.mixer.apps.is_empty() {
        let message = if app.mixer.loaded {
            "Play audio to adjust app volumes."
        } else {
            "Finding applications…"
        };
        draw.c.text(list, message, 13., p.muted, false, true);
    }
    for (i, d) in app.mixer.apps.iter().enumerate() {
        let row = app_row(card, i);
        if row.y + row.h < 0. || row.y > layout.height {
            continue;
        }
        if i > 0 {
            draw.c
                .fill(Area::new(row.x + 15., row.y, row.w - 30., 1.), 0., p.line);
        }
        draw.application(row, d);
    }
}

#[test]
fn device_and_app_controls_fit_compact_and_wide_panes() {
    for width in [260., 292., 395., 396., 475., 850.] {
        let card = Area::new(175., 51., width, 540.);
        for area in [section(card, 0), section(card, 1), app_row(card, 0)] {
            let (mute, track, value) = levels(area);
            assert!(mute.x >= area.x && mute.x + mute.w + 12. <= track.x);
            assert!(track.w > 40. && track.x + track.w + 12. <= value.x);
            assert!(value.x + value.w <= area.x + area.w);
            assert!(mute.y + mute.h <= area.y + area.h);
            if area.h == DEVICE {
                let select = selector(area);
                assert!(select.y + select.h < mute.y);
            }
        }
    }
}
