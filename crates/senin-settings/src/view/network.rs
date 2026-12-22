use super::{paint_switch, section_heading, App, Area, Canvas, Choice, Palette, Target};
use crate::network::{Action as A, Adapter, Field};

enum Line<'a> {
    Header(&'static str, Option<A>),
    Adapter(usize, &'a Adapter),
    Message(&'a str),
    Confirm(&'a str),
    Detail(&'a str, &'a str),
    Profile,
    Switch(&'static str, A, bool),
    Mode(&'static str, fn(bool) -> A, bool),
    Field(Field),
    Hardware,
    Editor,
    Gap,
}

fn lines(app: &App) -> Vec<Line<'_>> {
    let n = &app.network;
    let mut list = Vec::new();
    if let Some(e) = &n.editor {
        list.push(Line::Editor);
        if !n.status.is_empty() {
            list.push(Line::Message(&n.status));
        }
        list.push(Line::Detail("Profile", &e.profile.name));
        list.push(Line::Switch(
            "Connect automatically",
            A::AutoConnect,
            e.draft.autoconnect,
        ));
        list.push(Line::Gap);
        list.push(Line::Header("DNS", None));
        list.push(Line::Mode("Assignment", A::Dns, e.draft.manual_dns));
        if e.draft.manual_dns {
            list.push(Line::Field(Field::Dns));
            list.push(Line::Message(
                "Separate IPv4 or IPv6 addresses with commas.",
            ));
        }
        list.push(Line::Gap);
        list.push(Line::Header("IPv4", None));
        if e.ip_editable() {
            list.push(Line::Mode("IP assignment", A::Ip, e.draft.manual_ip));
            if e.draft.manual_ip {
                list.push(Line::Field(Field::Address));
                list.push(Line::Field(Field::Gateway));
            }
        } else {
            list.push(Line::Message("This profile uses a different IP method."));
        }
        if e.has_mtu() {
            list.push(Line::Gap);
            list.push(Line::Header("Advanced", None));
            list.push(Line::Field(Field::Mtu));
        }
        return list;
    }
    list.push(Line::Header("Network adapters", Some(A::Refresh)));
    if !n.status.is_empty() {
        list.push(Line::Message(&n.status));
    }
    if let Some(on) = n.data.radio {
        list.push(Line::Switch("Wi-Fi radio", A::Radio, on));
        if n.confirm == Some(A::Radio) {
            list.push(Line::Confirm("Turn off Wi-Fi for all adapters?"));
        }
    }
    if n.data.adapters.is_empty() {
        list.push(Line::Message(if n.busy() {
            "Checking adapters…"
        } else {
            "No network adapters found."
        }));
    }
    for (i, d) in n.data.adapters.iter().enumerate() {
        list.push(Line::Adapter(i, d));
        if n.confirm == Some(A::Toggle(i)) {
            list.push(Line::Confirm("Disconnect this adapter?"));
        }
    }
    if let Some(a) = n.current() {
        list.push(Line::Gap);
        list.push(Line::Header(
            "Connection details",
            a.configurable().then_some(A::Configure),
        ));
        if a.profiles.len() > 1 && a.configurable() {
            list.push(Line::Profile);
        } else if let Some(profile) = a.profiles.first() {
            list.push(Line::Detail("Profile", &profile.name));
        } else {
            list.push(Line::Detail("Interface", &a.device));
        }
        for (label, value) in &a.details {
            list.push(Line::Detail(label, value));
        }
        if !a.hardware.is_empty() {
            list.push(Line::Hardware);
            if n.hardware {
                for (label, value) in &a.hardware {
                    list.push(Line::Detail(label, value));
                }
            }
        }
    }
    list
}

impl Line<'_> {
    fn height(&self, w: f32) -> f32 {
        match self {
            Self::Gap => 12.,
            Self::Header(_, None) => 31.,
            Self::Header(..) => 38.,
            Self::Adapter(..) => 56.,
            Self::Detail(_, v) if w < 340. || v.chars().count() > (w * 0.085) as usize => 48.,
            Self::Detail(..) => 33.,
            Self::Message(_) => 30.,
            Self::Confirm(_) => {
                if w < 355. {
                    72.
                } else {
                    44.
                }
            }
            Self::Mode(..) | Self::Field(_) if w < 325. => 65.,
            _ => 44.,
        }
    }

    fn controls(&self, area: Area, mut add: impl FnMut(Target, Area)) {
        let right = area.x + area.w;
        let cy = area.y + area.h / 2.;
        let end = |width| Area::new(right - width, cy - 15., width, 30.);
        let mut net = |action, bounds| add(Target::Network(action), bounds);
        match *self {
            Self::Header(_, Some(action)) => {
                net(action, end(if action == A::Refresh { 82. } else { 100. }))
            }
            Self::Adapter(i, d) => {
                let mut hit = area;
                if d.toggleable() {
                    hit.w -= 60.;
                    net(A::Select(i), hit);
                    net(A::Toggle(i), Area::new(right - 60., area.y, 60., area.h));
                } else {
                    net(A::Select(i), hit);
                }
            }
            Self::Hardware => net(A::Hardware, area),
            Self::Editor => {
                net(A::Back, Area::new(area.x, cy - 16., 32., 32.));
                net(A::Save, end(80.));
            }
            Self::Confirm(_) => {
                let y = area.y + area.h - 36.;
                net(A::Cancel, Area::new(right - 162., y, 74., 30.));
                net(A::Confirm, Area::new(right - 81., y, 81., 30.));
            }
            Self::Profile => add(
                Target::Select(Choice::Profile),
                end((area.w * 0.65).min(300.)),
            ),
            Self::Switch(_, a, _) => net(a, area),
            Self::Mode(_, action, _) => {
                let x = right - 182.;
                for (i, v) in [false, true].into_iter().enumerate() {
                    net(
                        action(v),
                        Area::new(x + i as f32 * 91., area.y + area.h - 38., 91., 32.),
                    );
                }
            }
            Self::Field(f) => {
                let w = if area.h > 50. {
                    area.w
                } else {
                    (area.w * 0.64).min(380.)
                };
                net(
                    A::Input(f),
                    Area::new(right - w, area.y + area.h - 38., w, 32.),
                );
            }
            _ => {}
        }
    }
}

pub(super) fn height(app: &App, w: f32) -> f32 {
    lines(app).iter().map(|r| r.height(w)).sum()
}

fn each(app: &App, card: Area, mut f: impl FnMut(Line<'_>, Area)) {
    let mut y = card.y;
    for line in lines(app) {
        let h = line.height(card.w);
        f(line, Area::new(card.x, y, card.w, h));
        y += h;
    }
}

pub(super) fn controls(app: &App, card: Area, controls: &mut Vec<(Target, Area)>) {
    if app.network.busy() {
        return;
    }
    each(app, card, |line, area| {
        line.controls(area, |target, bounds| controls.push((target, bounds)))
    });
}

// Use the same geometry for pointer input, keyboard navigation and painting.
pub(super) fn paint(c: &mut Canvas, app: &App, card: Area, p: &Palette, hover: Option<Target>) {
    c.appearance(app.settings);
    let n = &app.network;
    each(app, card, |line, area| {
        let x = area.x;
        let y = area.y;
        let right = x + area.w;
        let cy = y + area.h * 0.5;
        let label = |reserve: f32| Area::new(x, y, area.w - reserve, area.h);
        let title = |reserve: f32| {
            if area.h > 50. {
                Area::new(x, y, area.w, 24.)
            } else {
                label(reserve)
            }
        };
        match &line {
            Line::Header(text, action) => {
                let reserve = match action {
                    Some(A::Refresh) => 94.,
                    Some(_) => 112.,
                    None => 0.,
                };
                section_heading(c, p, label(reserve), text);
            }
            Line::Adapter(i, d) => {
                let selected = n.selected == *i;
                let hot = matches!(hover,Some(Target::Network(A::Select(j)|A::Toggle(j))) if j==*i);
                let bg = Area::new(x, y + 1., area.w, area.h - 2.);
                if selected {
                    c.fill_alpha(bg, 10., p.blue, if hot { 33 } else { 23 });
                    c.outline_alpha(bg, 10., p.blue, 58);
                } else if hot {
                    c.fill(bg, 10., p.hover);
                }
                let icon = match d.kind.as_str() {
                    "wifi" | "wifi-p2p" => "wifi",
                    "ethernet" => "desk",
                    "bt" => "blue",
                    _ => "globe",
                };
                c.icon(
                    x + 23.,
                    cy,
                    21.,
                    icon,
                    if selected { p.blue } else { p.muted },
                );
                let w = area.w - 107.;
                let name = format!("{}  ·  {}", d.title, d.device);
                c.text(
                    Area::new(x + 45., cy - 19., w, 20.),
                    &name,
                    12.5,
                    p.text,
                    selected,
                    false,
                );
                let color = if d.connected() {
                    if p.main == senin_ui::BG {
                        0x71d2a4
                    } else {
                        0x21734f
                    }
                } else {
                    p.muted
                };
                c.fill(Area::new(x + 46., cy + 6., 6., 6.), 3., color);
                let status = if d.connected() && d.kind != "loopback" {
                    d.profiles.first().map_or_else(
                        || d.status().to_owned(),
                        |pr| format!("{} · {}", d.status(), pr.name),
                    )
                } else if d.kind == "loopback" {
                    "System interface".into()
                } else {
                    d.status().to_owned()
                };
                c.text(
                    Area::new(x + 58., cy, w - 13., 18.),
                    &status,
                    11.5,
                    p.muted,
                    false,
                    false,
                );
                if !d.toggleable() {
                    c.icon(
                        right - 29.,
                        cy,
                        16.,
                        if selected { "tick" } else { "right" },
                        if selected { p.blue } else { p.muted },
                    );
                }
            }
            Line::Editor => {
                if let Some(e) = &n.editor {
                    let text = format!("{} · {}", e.adapter.title, e.adapter.device);
                    c.text(
                        Area::new(x + 39., y, area.w - 130., area.h),
                        &text,
                        13.,
                        p.text,
                        true,
                        false,
                    );
                }
            }
            Line::Detail(text, value) => {
                let stacked = area.h > 40.;
                let w = (c.label_width(value, 12.).ceil() + 2.).min(if stacked {
                    area.w
                } else {
                    area.w * 0.68
                });
                c.text(
                    Area::new(
                        x,
                        y,
                        if stacked { area.w } else { area.w - w - 8. },
                        if stacked { 21. } else { area.h },
                    ),
                    text,
                    12.5,
                    p.text,
                    false,
                    false,
                );
                let a = if stacked {
                    Area::new(x, y + 20., area.w, 21.)
                } else {
                    Area::new(right - w, y, w, area.h)
                };
                c.text(a, value, 12., p.muted, false, false);
            }
            Line::Profile => c.text(label(area.w * 0.65), "Profile", 12.5, p.text, false, false),
            Line::Switch(text, ..) => c.text(label(48.), text, 12.5, p.text, false, false),
            Line::Mode(text, ..) => {
                c.text(title(186.), text, 12.5, p.text, false, false);
                let bg = Area::new(right - 182., y + area.h - 38., 182., 32.);
                c.fill(bg, 10., p.side);
                c.outline_alpha(bg, 10., p.text, 24);
            }
            Line::Field(f) => c.text(
                title(area.w * 0.64 + 4.),
                f.title(),
                12.5,
                p.text,
                false,
                false,
            ),
            Line::Confirm(text) => c.text(title(170.), text, 12., p.text, false, false),
            Line::Message(text) => c.text(
                area,
                text,
                11.5,
                if n.error && *text == n.status {
                    p.blue
                } else {
                    p.muted
                },
                false,
                false,
            ),
            Line::Gap | Line::Hardware => {}
        }
        line.controls(area, |target, b| {
            let Target::Network(action) = target else {
                return;
            };
            let hot = hover == Some(target);
            let focused = app.focus == Some(target);
            let mut ring = b;
            match action {
                A::Select(_) => ring = area,
                A::Toggle(_) | A::AutoConnect | A::Radio => {
                    let on = match &line {
                        Line::Adapter(_, d) => d.connected(),
                        Line::Switch(_, _, on) => *on,
                        _ => false,
                    };
                    let track = Area::new(
                        right
                            - if matches!(action, A::Toggle(_)) {
                                47.
                            } else {
                                34.
                            },
                        cy - 9.5,
                        34.,
                        19.,
                    );
                    paint_switch(c, track, p, if on { 1. } else { 0. });
                    ring = Area::new(track.x - 3., track.y - 3., 40., 25.);
                }
                A::Ip(value) | A::Dns(value) => {
                    let selected = matches!(&line,Line::Mode(_,_,on) if *on==value);
                    if selected || hot {
                        c.fill_alpha(b.inset(3.), 7., p.text, if selected { 26 } else { 12 });
                    }
                    c.text(
                        b,
                        if value { "Manual" } else { "Automatic" },
                        12.,
                        p.text,
                        selected,
                        true,
                    );
                }
                A::Input(f) => {
                    let Some(editor) = &n.editor else { return };
                    c.fill(b, 9., p.field);
                    c.outline_alpha(b, 9., p.text, if hot { 64 } else { 32 });
                    let i = f as usize;
                    n.inputs[i].paint(
                        c,
                        Area::new(b.x + 9., b.y, b.w - 18., b.h),
                        &editor.draft.values[i],
                        f.hint(),
                        12.,
                        focused,
                    );
                }
                A::Hardware => {
                    c.fill(Area::new(x, y, area.w, 1.), 0., p.line);
                    c.text(
                        label(32.),
                        "Hardware details",
                        12.5,
                        if hot { p.blue } else { p.text },
                        false,
                        false,
                    );
                    c.icon(
                        right - 12.,
                        cy,
                        16.,
                        if n.hardware { "chevup" } else { "chevdown" },
                        p.muted,
                    );
                }
                A::Back => {
                    if hot {
                        c.fill(b, 8., p.hover);
                    }
                    c.icon(b.x + 16., cy, 17., "left", p.text);
                }
                _ => {
                    let primary = matches!(action, A::Save | A::Confirm);
                    c.fill(
                        b,
                        8.,
                        if primary {
                            p.blue
                        } else if hot {
                            p.hover
                        } else {
                            p.side
                        },
                    );
                    c.outline_alpha(b, 8., p.text, 25);
                    let text = if n.busy() && matches!(action, A::Refresh | A::Save) {
                        "Working…".into()
                    } else {
                        n.label(action)
                    };
                    c.text(
                        b,
                        &text,
                        12.,
                        if primary { p.main } else { p.text },
                        primary,
                        true,
                    );
                }
            }
            if focused && (!hot || matches!(action, A::Input(_))) {
                c.outline_alpha(ring, 9., p.blue, 230);
            }
        });
    });
}
