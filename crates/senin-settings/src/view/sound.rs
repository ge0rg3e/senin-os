use super::{section_heading, App, Area, Canvas, Choice, Layout, Palette, Target};
use senin_audio::{Channel, Direction};

// Match the heading and row spacing in Appearance.
const ROW: f32 = 45.;
const SECTION: f32 = 3. * ROW;
const DIRECTIONS: [Direction; 2] = [Direction::Output, Direction::Input];
const APPS: f32 = SECTION * DIRECTIONS.len() as f32;

pub(super) fn height(app: &App) -> f32 {
    APPS + 34. + ROW * app.mixer.apps.len().max(1) as f32
}

fn heading(card: Area, offset: f32) -> Area {
    Area::new(card.x, card.y + offset, card.w, 24.)
}

fn row(card: Area, offset: f32) -> Area {
    Area::new(card.x, card.y + offset + 34., card.w, ROW)
}

fn selector(row: Area) -> Area {
    let width = (row.w * 0.56).clamp(200., 340.).min(row.w - 88.);
    Area::new(
        row.x + row.w - width,
        row.y + (row.h - 32.) / 2.,
        width,
        32.,
    )
}

fn selectable(app: &App, dir: Direction) -> bool {
    app.mixer
        .devices
        .iter()
        .any(|d| d.direction == Some(dir) && !d.default)
}

fn levels(row: Area) -> (Area, Area, Area) {
    let control = selector(row);
    let mute = Area::new(control.x, control.y, 32., 32.);
    let percent = Area::new(row.x + row.w - 44., control.y, 44., 32.);
    let x = mute.x + mute.w + 11.;
    let slider = Area::new(x, control.y, (percent.x - x - 12.).max(1.), 32.);
    (mute, slider, percent)
}

pub(super) fn controls(app: &App, card: Area, controls: &mut Vec<(Target, Area)>) {
    let add = |controls: &mut Vec<_>, d: &Channel, area| {
        let (mute, slider, _) = levels(area);
        controls.push((Target::Mute(d.id), mute));
        controls.push((Target::Volume(d.id), slider));
    };
    for (index, dir) in DIRECTIONS.into_iter().enumerate() {
        let top = index as f32 * SECTION;
        if selectable(app, dir) {
            controls.push((
                Target::Select(Choice::Device(dir)),
                selector(row(card, top)),
            ));
        }
        if let Some(d) = app.mixer.current(dir) {
            add(controls, d, row(card, top + ROW));
        }
    }
    for (i, d) in app.mixer.apps.iter().enumerate() {
        add(controls, d, row(card, APPS + ROW * i as f32));
    }
}

struct Painter<'a, 'b> {
    c: &'a mut Canvas<'b>,
    app: &'a App,
    p: &'a Palette,
    hover: Option<Target>,
}

impl Painter<'_, '_> {
    fn device(&mut self, card: Area, top: f32, dir: Direction) {
        let p = self.p;
        section_heading(self.c, p, heading(card, top), dir.label());
        let area = row(card, top);
        let control = selector(area);
        let current = self.app.mixer.current(dir);
        let choose = selectable(self.app, dir);
        if current.is_none() && !choose {
            let text = if !self.app.mixer.loaded {
                "Finding devices…"
            } else if dir == Direction::Output {
                "No output device connected"
            } else {
                "No input device connected"
            };
            self.c.text(area, text, 12.5, p.muted, false, false);
            return;
        }
        let title = match dir {
            _ if area.w < 360. => "Device",
            Direction::Output => "Playback device",
            Direction::Input => "Recording device",
        };
        let left = |y, h| Area::new(area.x, area.y + y, control.x - area.x - 8., h);
        let detail = current.map_or("", |d| d.detail.as_str());
        if detail.is_empty() {
            self.c
                .text(left(0., ROW), title, 12.5, p.text, false, false);
        } else {
            self.c
                .text(left(5., 18.), title, 12.5, p.text, false, false);
            self.c
                .text(left(23., 17.), detail, 11., p.muted, false, false);
        }
        // The common Settings renderer paints all interactive selectors.
        if let Some(d) = current {
            if !choose {
                self.c.text(control, &d.name, 12., p.text, false, false);
            }
            self.c
                .text(left(ROW, ROW), "Volume", 12.5, p.text, false, false);
            self.levels(row(card, top + ROW), d);
        }
    }

    fn levels(&mut self, area: Area, d: &Channel) {
        let p = self.p;
        let (mute, slider, percent) = levels(area);
        let cy = slider.y + slider.h / 2.;
        let target = Target::Mute(d.id);
        if self.hover == Some(target) {
            self.c.fill(mute, 9., p.hover);
        }
        if self.app.focus == Some(target) && self.hover != Some(target) {
            self.c.outline_alpha(mute, 9., p.blue, 180);
        }
        self.c.audio_icon(
            mute.x + 16.,
            cy,
            18.,
            d.direction == Some(Direction::Input),
            d.muted,
            if d.muted { p.muted } else { p.text },
        );

        let t = Target::Volume(d.id);
        let active =
            self.hover == Some(t) || self.app.pressed == Some(t) || self.app.focus == Some(t);
        let color = if d.muted { p.muted } else { p.blue };
        let w = slider.w * f32::from(d.volume.min(100)) / 100.;
        self.c
            .fill_alpha(Area::new(slider.x, cy - 2., slider.w, 4.), 2., p.text, 36);
        if w > 0. {
            self.c.fill(Area::new(slider.x, cy - 2., w, 4.), 2., color);
        }
        if active {
            self.c.fill_alpha(
                Area::new(slider.x + w - 10., cy - 10., 20., 20.),
                10.,
                color,
                48,
            );
        }
        self.c
            .fill(Area::new(slider.x + w - 6., cy - 6., 12., 12.), 6., color);
        self.c.text(
            percent,
            &format!("{}%", d.volume),
            12.,
            if d.muted { p.muted } else { p.text },
            false,
            true,
        );
    }

    fn application(&mut self, area: Area, d: &Channel) {
        let cy = area.y + area.h / 2.;
        if let Some(image) = &d.icon {
            self.c.photo(Area::new(area.x, cy - 10., 20., 20.), image);
        } else {
            self.c.icon(area.x + 10., cy, 17., "music", self.p.muted);
        }
        let name = Area::new(
            area.x + 29.,
            area.y,
            selector(area).x - area.x - 35.,
            area.h,
        );
        self.c.text(name, &d.name, 12.5, self.p.text, false, false);
        self.levels(area, d);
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
    for (i, dir) in DIRECTIONS.into_iter().enumerate() {
        draw.device(card, SECTION * i as f32, dir);
    }
    if app.mixer.failed {
        draw.c.text(
            heading(card, APPS),
            "Could not apply audio change",
            12.5,
            p.blue,
            true,
            false,
        );
    } else {
        section_heading(draw.c, p, heading(card, APPS), "Applications");
    }
    if app.mixer.apps.is_empty() {
        let message = if app.mixer.loaded {
            "Play audio to adjust app volumes."
        } else {
            "Finding applications…"
        };
        draw.c
            .text(row(card, APPS), message, 12.5, p.muted, false, false);
    }
    for (i, d) in app.mixer.apps.iter().enumerate() {
        let area = row(card, APPS + ROW * i as f32);
        if area.y + area.h >= 0. && area.y < layout.height {
            draw.application(area, d);
        }
    }
}

#[test]
fn sound_controls_align_with_selectors_and_stay_inside_their_rows() {
    for width in [260., 292., 360., 396., 475., 850.] {
        let card = Area::new(175., 51., width, 540.);
        let select = selector(row(card, 0.));
        assert!(select.x - card.x >= 88.);
        for top in [ROW, SECTION + ROW, APPS, APPS + ROW] {
            let area = row(card, top);
            let (mute, track, value) = levels(area);
            assert_eq!(mute.x, select.x);
            assert!(mute.x + mute.w + 10. <= track.x);
            assert!(track.w > 40. && track.x + track.w + 10. <= value.x);
            assert!(value.x + value.w <= area.x + area.w);
            assert!(mute.y + mute.h <= area.y + area.h);
            assert!(select.y + select.h < mute.y);
        }
    }
}
