use super::{paint_switch, section_heading, switch_track, App, Area, Canvas, Palette, Target};
use crate::peripherals::{Action as A, Command as C, Fx, Kind, Slider as S};

struct Item {
    area: Area,
    text: String,
    action: Option<A>,
    selected: bool,
    color: Option<u32>,
    heading: bool,
}
#[derive(Default)]
struct Layout {
    items: Vec<Item>,
    hero: Option<Area>,
    effect: Option<Area>,
    group: Option<Area>,
    x: f32,
    y: f32,
    w: f32,
}
impl Layout {
    fn item(&mut self, area: Area, text: impl Into<String>, action: Option<A>, selected: bool) {
        let color = if let Some(A::Color(v)) = action {
            Some(v)
        } else {
            None
        };
        self.items.push(Item {
            area,
            text: text.into(),
            action,
            selected,
            color,
            heading: false,
        })
    }
    fn row(&mut self, h: f32) -> Area {
        let r = Area::new(self.x, self.y, self.w, h);
        self.y += h;
        r
    }
    fn title(&mut self, label: &str, button: Option<(&str, A)>) {
        let mut r = self.row(42.);
        if let Some((text, a)) = button {
            let w = if text.len() > 10 { 126. } else { 90. };
            self.item(
                Area::new(r.x + r.w - w, r.y + 6., w, 30.),
                text,
                Some(a),
                false,
            );
            r.w -= w + 10.;
        }
        self.item(r, label, None, false);
        self.items.last_mut().unwrap().heading = true;
    }
    fn note(&mut self, text: impl Into<String>) {
        let r = self.row(24.);
        self.item(r, text, None, false);
    }
    fn grid(&mut self, min: f32, buttons: Vec<(String, A, bool)>) {
        if buttons.is_empty() {
            return;
        }
        let n = ((self.w + 6.) / (min + 6.)).floor().max(1.) as usize;
        let rows = buttons.len().div_ceil(n);
        let cols = buttons.len().div_ceil(rows);
        let pitch = (self.w + 6.) / cols as f32;
        for (i, (text, a, on)) in buttons.into_iter().enumerate() {
            let r = Area::new(
                self.x + (i % cols) as f32 * pitch,
                self.y + (i / cols) as f32 * 36. + 3.,
                pitch - 6.,
                30.,
            );
            self.item(r, text, Some(a), on);
        }
        self.y += 36. * rows as f32;
    }
    fn slider(&mut self, id: S, label: &str, v: u16) {
        let mut r = self.row(36.);
        let w = if r.w < 290. { 74. } else { 96. };
        self.item(Area::new(r.x, r.y, w, r.h), label, None, false);
        self.item(
            Area::new(r.x + r.w - 46., r.y, 46., r.h),
            format!("{v}{}", if id == S::Brightness { "%" } else { "" }),
            None,
            true,
        );
        r.x += w;
        r.w = (r.w - w - 52.).max(16.);
        self.item(r, format!("{label} {v}"), Some(A::Slider(id)), false);
    }
}
fn layout(app: &App, card: Area) -> Layout {
    let p = &app.peripherals.panel;
    let mut l = Layout {
        x: card.x,
        y: card.y,
        w: card.w,
        ..Default::default()
    };
    if !p.detail {
        l.title("Connected devices", None);
        if p.devices.is_empty() {
            l.note(if app.peripherals.busy() {
                "Looking for devices…"
            } else {
                "No supported USB keyboards or mice found."
            });
        } else {
            let cols = (((card.w + 12.) / 212.).floor() as usize).max(1);
            let width = ((card.w + 12.) / cols as f32 - 12.).min(320.);
            for (i, d) in p.devices.iter().enumerate() {
                let r = Area::new(
                    card.x + (width + 12.) * (i % cols) as f32,
                    l.y + (i / cols) as f32 * 188. + 5.,
                    width,
                    176.,
                );
                l.item(r, &d.name, Some(A::Select(i)), false);
            }
            l.y += p.devices.len().div_ceil(cols) as f32 * 188.;
        }
        l.title("General", None);
        return l;
    }
    let nav = l.row(32.);
    l.item(
        Area::new(nav.x, nav.y, 84., 30.),
        "Devices",
        Some(A::Back),
        false,
    );
    let Some(d) = p.device() else { return l };
    let k = d.kind;
    l.hero = Some(l.row(if l.w >= 330. { 88. } else { 168. }));
    if !p.message.is_empty() && p.message != "Applied" {
        l.note(&p.message)
    }
    if !d.access {
        return l;
    }
    if !k.effects().is_empty() {
        let w = l.w.min(300.);
        let x = l.x + (l.w - w) / 2.;
        let r = l.row(42.);
        for (i, name) in [
            if k.dpi().is_some() {
                "Performance"
            } else {
                "Keyboard"
            },
            "Lighting",
        ]
        .iter()
        .enumerate()
        {
            l.item(
                Area::new(x + i as f32 * w / 2., r.y + 3., w / 2., 32.),
                *name,
                Some(A::Lighting(i == 1)),
                p.lighting == (i == 1),
            );
        }
    }
    l.y += 10.;
    let start = l.y;
    l.x += 14.;
    l.w -= 28.;
    l.y += 6.;
    let light = p.light;
    if !p.lighting {
        if let Some((_, max)) = k
            .dpi()
            .filter(|_| !matches!(k, Kind::Sabre(_)) || p.stages.is_some())
        {
            l.title("Sensitivity", Some(("Apply DPI", A::ApplyDpi)));
            if let Some(s) = p.stages.as_ref().filter(|s| s.mask.count_ones() > 1) {
                l.grid(
                    62.,
                    s.dpi
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| s.mask & (1 << i) != 0)
                        .map(|(i, v)| {
                            (
                                format!("{i} · {v}"),
                                A::Send(C::Stage(i as u8)),
                                i == s.current,
                            )
                        })
                        .collect(),
                );
            }
            l.slider(S::Dpi, "DPI", p.dpi);
            let step = if p.dpi >= 30000 { 100 } else { 50 };
            let mut b = vec![(format!("−{step}"), A::Step(-step), false)];
            for v in [400, 800, 1600, 3200].into_iter().filter(|v| *v <= max) {
                b.push((v.to_string(), A::Preset(v), v == p.dpi))
            }
            b.push((format!("+{step}"), A::Step(step), false));
            l.grid(52., b);
            if matches!(k, Kind::Mouse(..) | Kind::Pulsar(_)) {
                let option = |text: String, c: C| (text, A::Send(c), p.applied.contains(&c));
                l.title("Sensor", None);
                l.note("Polling rate (Hz)");
                l.grid(
                    47.,
                    [125, 250, 500, 1000, 2000, 4000, 8000]
                        .into_iter()
                        .filter(|v| {
                            matches!(k, Kind::Pulsar(_))
                                || (*v != 250
                                    && (*v <= 1000
                                        || matches!(k, Kind::Mouse(_, _, true, true, _))))
                        })
                        .map(|v| option(v.to_string(), C::Rate(v)))
                        .collect(),
                );
                if matches!(k, Kind::Pulsar(_) | Kind::Mouse(_, _, _, _, true)) {
                    l.note("Lift-off distance");
                    l.grid(
                        62.,
                        ["Low", "Medium", "High"]
                            .into_iter()
                            .enumerate()
                            .map(|(i, t)| option(t.into(), C::Lift(i as u8)))
                            .collect(),
                    );
                }
                l.note("Sleep after");
                l.grid(
                    62.,
                    [1, 5, 10]
                        .map(|n| option(format!("{n} min"), C::Sleep(n * 60)))
                        .to_vec(),
                );
                if matches!(k, Kind::Pulsar(_)) {
                    for (id, name) in [
                        (171, "Motion Sync"),
                        (175, "Angle snapping"),
                        (177, "Ripple control"),
                    ] {
                        l.note(name);
                        l.grid(
                            54.,
                            [0, 1]
                                .map(|n| {
                                    option(
                                        if n == 0 { "Off" } else { "On" }.into(),
                                        C::Option(id, n),
                                    )
                                })
                                .to_vec(),
                        );
                    }
                    l.note("Debounce");
                    l.grid(
                        50.,
                        [0, 1, 2, 4, 8, 15]
                            .map(|n| option(format!("{n} ms"), C::Option(169, n)))
                            .to_vec(),
                    );
                }
            }
        }
        if matches!(k, Kind::Keyboard(..)) {
            if let Some(on) = p.game {
                let r = l.row(48.);
                l.item(r, "Game mode", Some(A::Send(C::Game(!on))), on);
            } else {
                l.title("Game mode", None);
                l.grid(
                    62.,
                    [false, true]
                        .map(|on| {
                            (
                                (if on { "On" } else { "Off" }).into(),
                                A::Send(C::Game(on)),
                                false,
                            )
                        })
                        .to_vec(),
                );
            }
        }
    }
    if p.lighting && !k.effects().is_empty() {
        if let Some(s) = &p.stages {
            l.y += 8.;
            let cols = if l.w >= 420. {
                5
            } else if l.w >= 255. {
                3
            } else {
                2
            };
            let pitch = (l.w + 6.) / cols as f32;
            for (i, label) in ["All zones", "Base", "Logo", "DPI", "Wheel"]
                .into_iter()
                .enumerate()
            {
                let zone = i.checked_sub(1);
                let r = Area::new(
                    l.x + (i % cols) as f32 * pitch,
                    l.y + (i / cols) as f32 * 36.,
                    pitch - 6.,
                    30.,
                );
                l.item(r, label, Some(A::Zone(zone)), p.zone == zone);
                if let Some(index) = zone {
                    let [red, green, blue] = s.zones[index];
                    l.items.last_mut().unwrap().color =
                        Some(u32::from_be_bytes([0, red, green, blue]));
                }
            }
            l.y += 36. * 5usize.div_ceil(cols) as f32;
        }
        let narrow = l.w < 300.;
        let r = l.row(if narrow { 80. } else { 46. });
        l.item(Area::new(r.x, r.y, 60., 42.), "Effect", None, false);
        let width = (r.w - 66. - if narrow { 0. } else { 96. }).min(170.);
        l.effect = Some(Area::new(r.x + 66., r.y + 5., width, 32.));
        l.item(
            Area::new(
                r.x + r.w - 82.,
                r.y + if narrow { 43. } else { 5. },
                82.,
                32.,
            ),
            "Apply",
            Some(A::ApplyLight),
            false,
        );
        if light.fx != Fx::Off {
            let no_level = matches!(light.fx, Fx::Spectrum | Fx::Wave)
                && !matches!(k, Kind::Keyboard(..) | Kind::Redragon);
            if !no_level {
                l.slider(S::Brightness, "Brightness", light.brightness.into());
            }
            if !matches!(light.fx, Fx::Spectrum | Fx::Wave) {
                let mut palette = vec![
                    0xff5868, 0xff983e, 0xffd05e, 0x55db98, 0x3acddd, 0x508eff, 0xad83ff, 0xfb79be,
                    0xffffff,
                ];
                if !palette.contains(&light.color) {
                    palette.push(light.color)
                }
                l.grid(
                    28.,
                    palette
                        .into_iter()
                        .map(|v| (format!("#{v:06X}"), A::Color(v), v == light.color))
                        .collect(),
                );
                let r = l.row(32.);
                l.item(
                    r,
                    format!("#{:06X}", light.color),
                    Some(A::Custom),
                    p.custom,
                );
                if p.custom {
                    for (id, name) in [(S::Red, "Red"), (S::Green, "Green"), (S::Blue, "Blue")] {
                        l.slider(id, name, p.slider(id).0)
                    }
                }
            }
            let speed = match k {
                Kind::Keyboard(..) | Kind::Mouse(..) => {
                    matches!(light.fx, Fx::Reactive | Fx::Stars)
                }
                Kind::Redragon => !matches!(light.fx, Fx::Static | Fx::Spectrum),
                _ => light.fx != Fx::Static,
            };
            if speed {
                l.note("Effect speed");
                let max = if light.fx == Fx::Stars && matches!(k, Kind::Keyboard(..)) {
                    3
                } else {
                    4
                };
                l.grid(
                    42.,
                    (1..=max)
                        .map(|s| (s.to_string(), A::Speed(s), light.speed == s))
                        .collect(),
                )
            }
            if light.fx == Fx::Wave && k != Kind::G915 {
                l.note("Direction");
                l.grid(
                    64.,
                    [true, false]
                        .map(|left| {
                            (
                                (if left { "Left" } else { "Right" }).into(),
                                A::Left(left),
                                left == light.left,
                            )
                        })
                        .to_vec(),
                );
            }
        }
    }
    if p.stages.is_some() && p.lighting {
        l.y += 6.;
        if p.zone == Some(2) {
            l.note("The DPI indicator is temporary.")
        } else {
            l.note("The DPI color follows the active stage after saving.")
        }
        let r = l.row(38.);
        let w = (r.w - 10.) / 2.;
        l.item(
            Area::new(r.x, r.y + 4., w, 30.),
            "Restore saved colors",
            Some(A::Send(C::Hardware)),
            false,
        );
        if p.zone != Some(2) {
            l.item(
                Area::new(r.x + w + 10., r.y + 4., w, 30.),
                "Save to mouse",
                Some(A::SaveZones),
                false,
            );
        }
    }
    if !p.lighting && d.keyboard_id().is_some() {
        if let Some(keys) = &p.keys {
            l.title(
                "Disabled keys",
                Some((if p.edit_keys { "Collapse" } else { "Edit" }, A::Keys)),
            );
            l.note(if keys.is_empty() {
                "None".into()
            } else {
                keys.iter()
                    .map(|k| match k.as_str() {
                        "volumeup" => "Volume up",
                        "volumedown" => "Volume down",
                        "mute" => "Mute",
                        other => other,
                    })
                    .collect::<Vec<_>>()
                    .join("   ·   ")
            });
            if p.edit_keys {
                l.note("Highlighted keys will be disabled for all users of this model.");
                l.note("Changes require administrator access and affect sign-in.");
                l.grid(
                    118.,
                    vec![
                        ("Enable all".into(), A::ResetKeys, false),
                        ("Save keys".into(), A::SaveKeys, false),
                    ],
                );
                for (group, rows) in crate::peripherals::keyfilter::ROWS.iter().enumerate() {
                    l.title(["Keyboard", "Navigation", "Numpad", "Media"][group], None);
                    for row in *rows {
                        let names: Vec<_> = row.split_whitespace().collect();
                        let w = names.iter().map(|k| k.len()).max().unwrap_or(1) as f32 * 7. + 12.;
                        l.grid(
                            w,
                            names
                                .into_iter()
                                .map(|key| {
                                    (key.into(), A::ToggleKey(key), keys.iter().any(|k| k == key))
                                })
                                .collect(),
                        );
                    }
                }
            }
        } else {
            l.title("Disabled keys", None);
            l.note("A custom keyd profile manages this keyboard.");
        }
    }
    l.y += 12.;
    l.group = Some(Area::new(card.x, start, card.w, l.y - start));
    l
}
pub(super) fn height(app: &App, w: f32) -> f32 {
    layout(app, Area::new(0., 0., w, 0.)).y
}
pub(super) fn controls(app: &App, card: Area, out: &mut Vec<(Target, Area)>) {
    if app.peripherals.busy() {
        return;
    }
    let layout = layout(app, card);
    for i in layout.items {
        if i.action == Some(A::ApplyLight) {
            if let Some(r) = layout.effect {
                out.push((Target::Select(super::Choice::Effect), r));
            }
        }
        if let Some(a) = i.action {
            out.push((Target::Peripheral(a), i.area))
        }
    }
}
pub(crate) fn peripheral_label(app: &App, a: A) -> String {
    layout(app, Area::new(0., 0., 476., 0.))
        .items
        .into_iter()
        .find(|i| i.action == Some(a))
        .map(|i| i.text)
        .unwrap_or_default()
}
pub(super) fn paint(c: &mut Canvas, app: &App, card: Area, p: &Palette, hover: Option<Target>) {
    let panel = &app.peripherals.panel;
    let layout = layout(app, card);
    if let Some(r) = layout.hero {
        if let Some(d) = panel.device() {
            let compact = r.h < 100.;
            let (cx, cy, x, y, w) = if compact {
                (r.x + 66., r.y + 42., r.x + 142., r.y + 18., r.w - 142.)
            } else {
                (r.x + r.w / 2., r.y + 55., r.x, r.y + 111., r.w)
            };
            product(
                c,
                p,
                (d.vendor, d.pid),
                d.kind,
                cx,
                cy,
                if compact { 78. } else { 108. },
            );
            c.text(
                Area::new(x, y, w, 24.),
                &d.name,
                16.,
                p.text,
                true,
                !compact,
            );
            let status = if !panel.status.is_empty() {
                &panel.status
            } else if d.kind.dpi().is_some() {
                "USB mouse"
            } else {
                "USB keyboard"
            };
            c.text(
                Area::new(x, y + 25., w, 21.),
                status,
                12.,
                p.muted,
                false,
                !compact,
            );
        }
    }
    if let Some(g) = layout.group {
        c.fill(g, 14., p.card);
        c.outline_alpha(g, 14., p.text, 26);
    }
    for i in layout.items {
        let r = i.area;
        if r.y + r.h < 46. {
            continue;
        }
        let Some(a) = i.action else {
            if i.heading {
                section_heading(c, p, r, &i.text)
            } else {
                c.text(
                    r,
                    &i.text,
                    12.,
                    if i.selected { p.text } else { p.muted },
                    false,
                    i.selected,
                );
            }
            continue;
        };
        let t = Some(Target::Peripheral(a));
        let hot = hover == t || app.pressed == t;
        let cy = r.y + r.h / 2.;
        if let A::Select(index) = a {
            let d = &panel.devices[index];
            let mouse = d.kind.dpi().is_some();
            c.fill(
                r,
                14.,
                if hot {
                    p.hover
                } else if p.card == p.main {
                    p.side
                } else {
                    p.card
                },
            );
            c.outline_alpha(
                r,
                14.,
                if hot || app.focus == t {
                    p.blue
                } else {
                    p.text
                },
                if hot || app.focus == t { 175 } else { 26 },
            );
            product(
                c,
                p,
                (d.vendor, d.pid),
                d.kind,
                r.x + r.w / 2.,
                r.y + 60.,
                98.,
            );
            let title = Area::new(r.x + 14., r.y + 117., r.w - 40., 22.);
            c.text(title, &i.text, 12.5, p.text, true, false);
            c.fill(
                Area::new(r.x + 15., r.y + 150., 6., 6.),
                3.,
                if d.access {
                    if p.main == p.card {
                        0x71d6b5
                    } else {
                        0x168460
                    }
                } else {
                    p.blue
                },
            );
            let subtitle = if !d.access {
                "USB access required"
            } else if mouse {
                "Mouse"
            } else {
                "Keyboard"
            };
            c.text(
                Area::new(r.x + 28., r.y + 143., r.w - 52., 20.),
                subtitle,
                11.5,
                p.muted,
                false,
                false,
            );
            c.icon(
                r.x + r.w - 18.,
                r.y + 140.,
                16.,
                "right",
                if hot { p.blue } else { p.muted },
            );
            continue;
        } else if a == A::Back {
            if hot {
                c.fill(r, 8., p.hover)
            }
            c.icon(r.x + 10., cy, 16., "left", p.text);
            c.text(
                Area::new(r.x + 23., r.y, r.w - 23., r.h),
                &i.text,
                12.5,
                p.text,
                false,
                false,
            );
        } else if let A::Lighting(on) = a {
            let x = if on { r.x - r.w } else { r.x };
            if !on {
                let track = Area::new(x, r.y, r.w * 2., r.h);
                c.fill(track, 10., p.field);
                c.outline_alpha(track, 10., p.text, 24);
            }
            if i.selected || hot {
                c.fill_alpha(
                    Area::new(r.x + 3., r.y + 3., r.w - 6., r.h - 6.),
                    7.,
                    p.text,
                    if i.selected { 25 } else { 11 },
                );
            }
            c.text(
                r,
                &i.text,
                12.5,
                if i.selected { p.text } else { p.muted },
                i.selected,
                true,
            );
        } else if matches!(a, A::Send(C::Game(_))) && panel.game.is_some() {
            c.text(r, &i.text, 12.5, p.text, true, false);
            paint_switch(c, switch_track(r), p, if i.selected { 1. } else { 0. });
            c.fill(Area::new(r.x, r.y + r.h, r.w, 1.), 0., p.line);
        } else if let A::Slider(id) = a {
            let (v, lo, hi) = panel.slider(id);
            let f = f32::from(v.saturating_sub(lo).min(hi - lo)) / f32::from(hi - lo);
            let w = (r.w - 12.) * f;
            let col = match id {
                S::Red => 0xff6470,
                S::Green => 0x49c68d,
                S::Blue => 0x528ffb,
                _ => p.blue,
            };
            c.fill_alpha(Area::new(r.x + 6., cy - 2., r.w - 12., 4.), 2., p.text, 36);
            if w > 0. {
                c.fill(Area::new(r.x + 6., cy - 2., w, 4.), 2., col)
            }
            c.fill(Area::new(r.x + w, cy - 6., 12., 12.), 6., col);
        } else if a == A::Custom {
            c.fill(
                Area::new(r.x + 6., cy - 7., 14., 14.),
                4.,
                panel.light.color,
            );
            c.text(
                Area::new(r.x + 30., r.y, r.w - 130., r.h),
                &i.text,
                12.,
                p.muted,
                false,
                false,
            );
            c.text(
                Area::new(r.x + r.w - 105., r.y, 90., r.h),
                "Custom color",
                12.,
                if hot { p.blue } else { p.text },
                false,
                true,
            );
            c.icon(
                r.x + r.w - 8.,
                cy,
                14.,
                if i.selected { "chevup" } else { "chevdown" },
                p.muted,
            );
        } else if let A::Color(color) = a {
            let x = r.x + r.w / 2.;
            c.fill(Area::new(x - 10., cy - 10., 20., 20.), 10., color);
            c.outline_alpha(Area::new(x - 10., cy - 10., 20., 20.), 10., p.text, 50);
            if hot || i.selected {
                c.outline_alpha(Area::new(x - 12., cy - 12., 24., 24.), 12., p.text, 210);
            }
        } else {
            let primary = matches!(a, A::ApplyDpi | A::ApplyLight);
            c.fill(
                r,
                8.,
                if primary {
                    p.blue
                } else if i.selected {
                    p.selected
                } else if hot {
                    p.hover
                } else {
                    p.field
                },
            );
            c.outline_alpha(
                r,
                8.,
                if i.selected { p.blue } else { p.text },
                if hot || i.selected { 104 } else { 26 },
            );
            if let Some(color) = i.color {
                if app.focus == t && !hot {
                    c.outline_alpha(r, 8., p.blue, 200);
                }
                c.fill(Area::new(r.x + 10., cy - 5., 10., 10.), 5., color);
                c.text(
                    Area::new(r.x + 24., r.y, r.w - 26., r.h),
                    &i.text,
                    12.,
                    p.text,
                    i.selected,
                    true,
                );
                continue;
            }
            c.text(
                r,
                &i.text,
                12.,
                if primary {
                    p.main
                } else if i.selected {
                    p.blue
                } else {
                    p.text
                },
                i.selected || primary,
                true,
            );
        }
        if app.focus == t && !hot {
            c.outline_alpha(r, 8., p.blue, 200);
        }
    }
}

// Product artwork from OpenPeripherals. Use a generic symbol for unpictured models.
fn product(c: &mut Canvas, p: &Palette, model: (u16, u16), kind: Kind, x: f32, y: f32, h: f32) {
    use std::sync::OnceLock;
    use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};
    // Prefilter at half size twice to keep the fine details of individual keys
    // from aliasing when the product photo is drawn at card size.
    fn thumbnail(bytes: &[u8]) -> Pixmap {
        let mut src = Pixmap::decode_png(bytes).expect("bundled peripheral image");
        for _ in 0..2 {
            let mut dst = Pixmap::new(src.width() / 2, src.height() / 2).unwrap();
            dst.draw_pixmap(
                0,
                0,
                src.as_ref(),
                &PixmapPaint {
                    quality: FilterQuality::Bilinear,
                    ..Default::default()
                },
                Transform::from_scale(0.5, 0.5),
                None,
            );
            src = dst;
        }
        src
    }
    static MOUSE: OnceLock<Pixmap> = OnceLock::new();
    static KEYBOARD: OnceLock<Pixmap> = OnceLock::new();
    let image = match model {
        (0x1b1c, 0x1b2f) => {
            MOUSE.get_or_init(|| thumbnail(include_bytes!("../../assets/corsair-sabre-rgb.png")))
        }
        (0x1532, 0x0226) => KEYBOARD
            .get_or_init(|| thumbnail(include_bytes!("../../assets/razer-huntsman-elite.png"))),
        _ => {
            if kind.dpi().is_some() {
                c.outline_alpha(Area::new(x - 18., y - 28., 36., 56.), 18., p.muted, 230);
                c.fill(Area::new(x - 2., y - 18., 4., 11.), 2., p.muted);
            } else {
                c.icon(x, y, 68., "keys", p.muted)
            }
            return;
        }
    };

    let scale = h / image.height() as f32;
    c.pixels.draw_pixmap(
        0,
        0,
        image.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bicubic,
            ..Default::default()
        },
        Transform::from_scale(scale, scale)
            .post_translate(x - image.width() as f32 * scale / 2., y - h / 2.),
        None,
    );
}
