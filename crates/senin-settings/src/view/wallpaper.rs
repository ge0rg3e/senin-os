use super::{App, Area, Canvas, Layout, Palette, Target};
use crate::wallpaper::{selected_style, Action, Control, Gallery, PRESETS, STYLES, TABS};

pub(super) struct Panel {
    heading: Area,
    depth: Area,
    style: Area,
    rows: Vec<(Control, Area)>,
    strip: Area,
    editor: Area,
    browse: Area,
    preview: Area,
    tiles: [Area; PRESETS.len()],
    pub bottom: f32,
}

fn segment(a: Area, i: usize) -> Area {
    let w = (a.w - 6.) / 3.;
    Area::new(a.x + 3. + i as f32 * w, a.y + 3., w, a.h - 6.)
}
impl Panel {
    pub fn new(x: f32, y: f32, w: f32, g: &Gallery) -> Self {
        let stacked = w < 360.;
        let heading = Area::new(x, y, w, 30.);
        let images = heading.y + heading.h + 10.;
        let tile_w = if stacked {
            (w - 10.) / 2.
        } else {
            ((w - 28.) / 4.).min(165.)
        };
        let tile_h = (tile_w * if stacked { 0.5625 } else { 0.45 }).round();
        let preview = if stacked {
            Area::new(x, images, w, (w * 0.5625).round())
        } else {
            Area::new(x, images, w - 2. * tile_w - 28., 2. * tile_h + 30.)
        };
        let top = if stacked {
            preview.y + preview.h + 30.
        } else {
            images
        };
        let left = x + w - 2. * tile_w - 10.;
        let tile = |col: f32, row: f32| {
            Area::new(
                left + col * (tile_w + 10.),
                top + row * (tile_h + 30.),
                tile_w,
                tile_h,
            )
        };
        let depth = Area::new(x, top + 2. * tile_h + 62., w, 30.);
        let width = (w - 20.) / 3.;
        let photo = |i: f32| {
            Area::new(
                x + i * (width + 10.),
                depth.y + 36.,
                width,
                (width * 0.5625).round(),
            )
        };
        let tiles = [
            tile(0., 0.),
            tile(1., 0.),
            tile(0., 1.),
            photo(0.),
            photo(1.),
            photo(2.),
        ];
        let browse = tile(1., 1.);
        let style = Area::new(x, photo(0.).y + photo(0.).h + 33., w, 30.);
        let strip = Area::new(
            x,
            style.y + 38.,
            w,
            ((w - 24.) / 4. * 0.5625).clamp(35., 90.),
        );
        let editor_top = strip.y
            + strip.h
            + if g.options.mode == 2 {
                32.
            } else if w < 430. {
                148.
            } else {
                122.
            };
        use Control::*;
        let mut fields = Vec::new();
        if g.advanced && g.options.mode != 2 {
            match g.tab {
                0 => {
                    fields.extend([Font, Size, Color]);
                    if g.options.color == 6 {
                        fields.extend([Red, Green, Blue]);
                    }
                    fields.extend([Opacity, Date, Format]);
                }
                1 => {
                    fields.extend([X, Y]);
                    if g.options.mode == 0 {
                        fields.push(Depth);
                    }
                }
                _ => {
                    fields.extend([Dim, Motion]);
                    if g.options.motion != 0 {
                        fields.push(Speed);
                    }
                }
            }
        }
        let editor = Area::new(
            x,
            editor_top,
            w,
            if fields.is_empty() {
                0.
            } else {
                58. + fields.len() as f32 * 44. + if g.tab == 1 { 38. } else { 0. }
            },
        );
        let rows = fields
            .into_iter()
            .enumerate()
            .map(|(i, k)| {
                (
                    k,
                    Area::new(x + 14., editor.y + 48. + 44. * i as f32, w - 28., 44.),
                )
            })
            .collect();
        Self {
            style,
            strip,
            editor,
            rows,
            heading,
            depth,
            browse,
            preview,
            tiles,
            bottom: editor.y + editor.h,
        }
    }

    fn screens(&self) -> Area {
        let s = self.strip;
        let width = if s.w < 430. {
            s.w
        } else {
            (s.w - 95.).min(344.)
        };
        Area::new(
            s.x + s.w - width,
            s.y + s.h + if s.w < 430. { 57. } else { 31. },
            width,
            34.,
        )
    }
    fn tabs(&self) -> Area {
        let a = self.editor;
        Area::new(a.x + 8., a.y + 8., a.w - 16., 34.)
    }
    fn picture(&self) -> Area {
        let a = self.preview;
        let w = a.w.min(a.h * 16. / 9.);
        let h = w * 9. / 16.;
        Area::new(a.x + (a.w - w) / 2., a.y + (a.h - h) / 2., w, h)
    }
    pub fn controls(&self, app: &App, out: &mut Vec<(Target, Area)>) {
        for (i, &area) in self
            .tiles
            .iter()
            .take(app.wallpaper.items.len())
            .enumerate()
        {
            out.push((Target::Wallpaper(Action::Pick(i)), area));
        }
        out.push((Target::Wallpaper(Action::Browse), self.browse));
        let mut add = |action, area| out.push((Target::Wallpaper(action), area));
        let s = self.strip;
        let step = (s.w + 8.) / STYLES.len() as f32;
        for i in 0..STYLES.len() {
            add(
                Action::Style(i),
                Area::new(s.x + i as f32 * step, s.y, step - 8., s.h + 24.),
            );
        }
        if app.wallpaper.options.mode == 2 {
            return;
        }
        add(Action::Position, self.picture());
        let screens = self.screens();
        for i in 0..3 {
            add(Action::Show(i), segment(screens, i as usize));
        }
        let y = screens.y + 44.;
        add(
            Action::Depth,
            Area::new(s.x, y, (s.w - 105.).min(160.), 32.),
        );
        add(Action::Advanced, Area::new(s.x + s.w - 101., y, 101., 32.));
        if !app.wallpaper.advanced {
            return;
        }
        for i in 0..TABS.len() {
            add(Action::Tab(i), segment(self.tabs(), i));
        }
        for &(control, row) in &self.rows {
            let end = row.x + row.w;
            let name = (row.w * 0.32).min(130.);
            if control == Control::Color {
                let step = ((row.w - 44.) / 7.).min(34.);
                for i in 0..7 {
                    add(
                        Action::Color(i),
                        Area::new(end - step * (7 - i) as f32, row.y + 7., step, 30.),
                    );
                }
            } else if control.choices().is_empty() {
                add(
                    Action::Slider(control),
                    Area::new(row.x + name, row.y + 4., row.w - name - 62., 36.),
                );
            } else if control == Control::Date {
                add(
                    Action::Adjust(control, true),
                    Area::new(end - 42., row.y + 6., 42., 32.),
                );
            } else {
                for up in [false, true] {
                    add(
                        Action::Adjust(control, up),
                        Area::new(end - if up { 28. } else { 148. }, row.y + 8., 28., 28.),
                    );
                }
            }
        }
        if app.wallpaper.tab == 1 {
            add(
                Action::Center,
                Area::new(s.x + 10., self.bottom - 44., 115., 32.),
            );
        }
    }

    pub fn paint(
        &self,
        c: &mut Canvas<'_>,
        app: &App,
        layout: &Layout,
        p: &Palette,
        hover: Option<Target>,
    ) {
        super::section_heading(c, p, self.heading, "Wallpaper");
        super::section_heading(c, p, self.depth, "Depth wallpapers");
        let g = &app.wallpaper;
        super::section_heading(c, p, self.style, "Clock style");
        let screens = self.screens();
        let s = self.strip;
        if g.options.mode != 2 {
            let label = if s.w < 430. {
                Area::new(s.x, screens.y - 27., s.w, 25.)
            } else {
                Area::new(s.x, screens.y, 84., 34.)
            };
            c.text(label, "Show on", 12., p.text, false, false);
            c.fill(screens, 10., p.main);
        }
        if !self.rows.is_empty() {
            c.fill(self.editor, 14., p.field);
            c.outline_alpha(self.editor, 14., p.text, 18);
            c.fill(self.tabs(), 10., p.main);
        }
        for (i, &(control, row)) in self.rows.iter().enumerate() {
            if i != 0 {
                c.fill_alpha(Area::new(row.x, row.y, row.w, 1.), 0., p.text, 16);
            }
            let name = match control {
                Control::X => "Across",
                Control::Y => "Vertical",
                Control::Motion => "Motion",
                Control::Format => "Format",
                _ => control.name(),
            };
            c.text(
                Area::new(row.x, row.y, 130., row.h),
                name,
                12.,
                p.text,
                false,
                false,
            );
            if !matches!(control, Control::Color | Control::Date) {
                let value = if control.choices().is_empty() {
                    Area::new(row.x + row.w - 54., row.y, 56., row.h)
                } else {
                    Area::new(row.x + row.w - 120., row.y, 92., row.h)
                };
                c.text(value, &control.label(g.options), 12., p.muted, false, true);
            }
        }
        let preview = self.picture();
        c.fill(preview, 12., p.card);
        if let Some(img) = g.preview.as_ref().or(g.current.as_ref()) {
            c.photo_rounded(preview, img, 12.);
        }
        c.outline_alpha(preview, 12., p.text, 30);
        c.text(
            Area::new(preview.x, preview.y + preview.h + 3., preview.w, 21.),
            if g.options.mode == 2 && g.status.is_empty() {
                "Current wallpaper"
            } else if g.status.is_empty() {
                "Drag to position clock"
            } else {
                &g.status
            },
            11.5,
            p.muted,
            false,
            true,
        );
        for &(target, a) in &layout.controls {
            let Target::Wallpaper(action) = target else {
                continue;
            };
            let hot =
                hover == Some(target) || app.focus == Some(target) || app.pressed == Some(target);
            match action {
                Action::Style(i) => {
                    let selected = selected_style(g.options) == Some(i);
                    let photo = Area::new(a.x, a.y, a.w, a.h - 24.);
                    if let Some(img) = g.samples.get(i) {
                        c.photo_rounded(photo, img, 9.);
                    } else {
                        c.fill(photo, 9., p.field);
                    }
                    c.outline_alpha(
                        photo,
                        9.,
                        if selected || hot { p.blue } else { p.text },
                        if selected || hot { 255 } else { 24 },
                    );
                    if selected && a.w > 78. {
                        let check = Area::new(a.x + a.w - 20., a.y + 4., 16., 16.);
                        c.fill(check, 8., p.blue);
                        c.text(check, "✓", 11., p.main, true, true);
                    }
                    c.text(
                        Area::new(a.x, a.y + photo.h + 2., a.w, 21.),
                        &g.label(action),
                        12.,
                        if selected { p.text } else { p.muted },
                        selected,
                        true,
                    );
                    continue;
                }
                Action::Depth => {
                    c.text(a, "Depth effect", 12., p.text, false, false);
                    super::paint_switch(
                        c,
                        super::switch_track(a),
                        p,
                        if g.options.mode == 0 { 1. } else { 0. },
                    );
                    if hot {
                        c.outline_alpha(a, 8., p.blue, 120);
                    }
                    continue;
                }
                Action::Center | Action::Advanced => {
                    if hot {
                        c.fill(a, 8., p.hover);
                    }
                    let label = if action == Action::Advanced {
                        if g.advanced {
                            "Advanced  ⌃"
                        } else {
                            "Advanced  ⌄"
                        }
                    } else {
                        "Auto position"
                    };
                    c.text(a, label, 12., p.blue, true, true);
                    continue;
                }
                Action::Show(_) | Action::Tab(_) => {
                    let selected = match action {
                        Action::Show(i) => g.options.show == i,
                        Action::Tab(i) => g.tab == i,
                        _ => false,
                    };
                    if selected || hot {
                        c.fill(a, 8., if selected { p.selected } else { p.hover });
                    }
                    if hot {
                        c.outline_alpha(a, 8., p.blue, 145);
                    }
                    c.text(
                        a,
                        &g.label(action),
                        11.5,
                        if selected { p.text } else { p.muted },
                        selected,
                        true,
                    );
                    continue;
                }
                Action::Color(i) => {
                    let rgb = u32::from_be_bytes([
                        0,
                        g.options.red as u8,
                        g.options.green as u8,
                        g.options.blue as u8,
                    ]);
                    let colors = [
                        p.main, 0xffffff, 0x080a12, 0xffefd0, 0xb9e8ff, 0xffbcc9, rgb,
                    ];
                    let d = (a.w - 6.).min(22.);
                    let circle = Area::new(a.x + (a.w - d) / 2., a.y + (a.h - d) / 2., d, d);
                    c.fill(circle, d / 2., colors[i as usize]);
                    c.outline_alpha(circle, d / 2., p.text, 50);
                    if i == 0 || i == 6 {
                        c.text(
                            circle,
                            if i == 0 { "A" } else { "+" },
                            11.,
                            if i == 0 || g.options.green < 130 {
                                p.text
                            } else {
                                0x101010
                            },
                            true,
                            true,
                        );
                    }
                    if hot || i == g.options.color {
                        c.outline_alpha(
                            Area::new(circle.x - 2., circle.y - 2., d + 4., d + 4.),
                            d / 2. + 2.,
                            p.blue,
                            255,
                        );
                    }
                    continue;
                }
                Action::Slider(control) => {
                    let (lo, hi) = control.range();
                    let t = (control.value(g.options) - lo) as f32 / (hi - lo) as f32;
                    let y = a.y + a.h / 2.;
                    c.fill(Area::new(a.x, y - 2., a.w, 4.), 2., p.line);
                    if t > 0. {
                        c.fill(Area::new(a.x, y - 2., a.w * t, 4.), 2., p.blue);
                    }
                    let r = if hot { 8. } else { 6.5 };
                    let knob = Area::new(a.x + a.w * t - r, y - r, 2. * r, 2. * r);
                    c.fill(knob, r, 0xffffff);
                    c.outline_alpha(knob, r, 0x101010, 60);
                    continue;
                }
                Action::Position => {
                    if hot {
                        c.outline_alpha(a, 12., p.blue, 225);
                    }
                    continue;
                }
                Action::Adjust(control, up) => {
                    if hot {
                        c.fill(a, 8., p.hover);
                    }
                    if control == Control::Date {
                        super::paint_switch(
                            c,
                            super::switch_track(a),
                            p,
                            if g.options.date == 0 { 1. } else { 0. },
                        );
                    } else {
                        c.text(
                            a,
                            if up { "›" } else { "‹" },
                            19.,
                            if hot { p.blue } else { p.text },
                            false,
                            true,
                        );
                    }
                    continue;
                }
                _ => {}
            }
            if let Action::Pick(i) = action {
                let item = &g.items[i];
                c.fill(a, 9., p.card);
                if let Some(img) = &item.image {
                    c.photo_rounded(a, img, 9.);
                    if g.current
                        .as_ref()
                        .is_some_and(|cur| cur.data() == img.data())
                    {
                        let badge = Area::new(a.x + a.w - 23., a.y + 5., 18., 18.);
                        c.fill(badge, 9., p.blue);
                        c.text(badge, "\u{2713}", 12., p.main, true, true);
                    }
                }
            } else {
                c.fill(a, 9., if hot { p.hover } else { p.field });
                c.icon(
                    a.x + a.w * 0.5,
                    a.y + a.h * 0.5,
                    24.,
                    "plus",
                    if hot { p.blue } else { p.text },
                );
            }
            let label = g.label(action);
            let text = if action == Action::Browse && c.label_width(&label, 11.5) > a.w {
                "Browse…"
            } else {
                &label
            };
            c.text(
                Area::new(a.x, a.y + a.h + 3., a.w, 21.),
                text,
                11.5,
                p.muted,
                false,
                true,
            );
            c.outline_alpha(
                a,
                9.,
                if hot { p.blue } else { p.text },
                if hot { 225 } else { 22 },
            );
        }
    }
}

#[test]
fn wallpaper_preview_spans_both_rows_on_wide_windows() {
    let panel = Panel::new(0., 0., 476., &Gallery::default());
    let [senin, lagoon, sunset, ..] = panel.tiles;
    assert_eq!(panel.preview.w, 224.);
    assert_eq!(panel.preview.y, senin.y);
    assert_eq!(panel.preview.y + panel.preview.h, sunset.y + sunset.h);
    assert_eq!(panel.preview.x + panel.preview.w + 18., senin.x);
    assert_eq!(lagoon.x + lagoon.w, 476.);
}

#[test]
fn appearance_search_reveals_wallpaper_and_all_choices_are_reachable() {
    use crate::{view::Page, wallpaper::Item};
    use senin_display::{Configure, Key, Modifiers, NamedKey};
    let (mut stream, _peer) = std::os::unix::net::UnixStream::pair().unwrap();
    let mut app = App::new();
    app.settings.available = true;
    app.wallpaper.items = PRESETS
        .into_iter()
        .map(|name| Item { name, image: None })
        .collect();
    for (width, height, advanced) in [
        (376, 285, false),
        (376, 285, true),
        (707, 527, false),
        (1200, 800, true),
    ] {
        app.wallpaper.advanced = advanced;
        let config = Configure {
            width,
            height,
            serial: 1,
        };
        app.config = Some(config);
        app.query = "Wallpaper".into();
        assert!(app.pages() == [Page::Appearance]);
        app.pane_scroll = usize::MAX;
        app.focus = Some(Target::Search);
        let before = Layout::new(&app, config);
        app.keyboard(
            &mut stream,
            &before,
            Key::Named(NamedKey::Enter),
            Modifiers::default(),
        )
        .unwrap();
        let layout = Layout::new(&app, config);
        let picks: Vec<_> = layout
            .controls
            .iter()
            .filter(|(t, _)| matches!(t, Target::Wallpaper(_)))
            .collect();
        assert_eq!(
            picks
                .iter()
                .any(|(t, _)| matches!(t, Target::Wallpaper(Action::Slider(_)))),
            advanced
        );
        assert!(picks
            .iter()
            .any(|(t, _)| *t == Target::Wallpaper(Action::Style(0))));
        assert!(picks
            .iter()
            .any(|(t, _)| *t == Target::Wallpaper(Action::Show(2))));
        for (i, name) in PRESETS.iter().enumerate() {
            let action = Action::Pick(i);
            assert!(picks[i].0 == Target::Wallpaper(action));
            assert_eq!(app.wallpaper.label(action), *name);
        }
        assert!(picks[PRESETS.len()].0 == Target::Wallpaper(Action::Browse));
        let [senin, lagoon, sunset] = std::array::from_fn(|i| picks[i].1);
        let browse = picks[PRESETS.len()].1;
        assert_eq!(senin.x, sunset.x);
        assert_eq!(senin.y, lagoon.y);
        assert_eq!(browse.x, lagoon.x);
        assert_eq!(browse.y, sunset.y);
        assert!(senin.y + senin.h < sunset.y);
        assert!(senin.x + senin.w < lagoon.x);
        for &(target, _) in picks {
            app.focus = Some(target);
            app.reveal_focused(&Layout::new(&app, config));
            let view = Layout::new(&app, config);
            let (_, a) = view.controls.iter().find(|(t, _)| *t == target).unwrap();
            assert!(a.y >= senin_ui::HEADER_HEIGHT && a.y + a.h <= view.height);
            assert!(a.x >= view.side && a.x + a.w <= view.width);
            assert!(view.hit((a.x + 5., a.y + 5.)) == Some(target));
        }
    }
}

#[test]
fn clock_editor_fits_all_sections() {
    use senin_display::Configure;
    let mut app = App::new();
    app.wallpaper.sample_fuji();
    app.wallpaper.advanced = true;
    for width in [238., 680.] {
        for tab in 0..3 {
            app.wallpaper.tab = tab;
            app.wallpaper.options.color = if width < 300. { 6 } else { 0 };
            app.wallpaper.options.motion = 2;
            let mut panel = Panel::new(12., 0., width, &app.wallpaper);
            panel = Panel::new(12., 12. - panel.style.y, width, &app.wallpaper);
            let mut layout = Layout::new(
                &app,
                Configure {
                    width: 900,
                    height: 900,
                    serial: 1,
                },
            );
            layout.controls.clear();
            panel.controls(&app, &mut layout.controls);
            for (_, a) in &layout.controls {
                assert!(a.x >= 12. && a.x + a.w <= 12. + width + 0.01 && a.w > 0.);
                assert!(a.y + a.h <= panel.bottom);
            }
            if let Some(dir) = std::env::var_os("SENIN_CLOCK_PREVIEW") {
                let fonts = senin_ui::Fonts::load().unwrap();
                let mut c = Canvas::new(
                    tiny_skia::Pixmap::new(width as u32 + 24, panel.bottom as u32 + 12).unwrap(),
                    1.,
                    &fonts,
                );
                let p = Palette::new(app.settings);
                c.fill(
                    Area::new(0., 0., width + 24., panel.bottom + 12.),
                    0.,
                    p.card,
                );
                panel.paint(&mut c, &app, &layout, &p, None);
                c.pixels
                    .save_png(std::path::Path::new(&dir).join(format!("editor-{width}-{tab}.png")))
                    .unwrap();
            }
        }
    }
}
