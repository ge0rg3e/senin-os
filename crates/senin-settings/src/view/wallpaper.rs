use super::{App, Area, Canvas, Layout, Palette, Target};
use crate::wallpaper::{preset, Action, Control, PRESETS, STYLES};

pub(super) struct Panel {
    heading: Area,
    depth: Area,
    style: Area,
    advanced: bool,
    browse: Area,
    preview: Area,
    tiles: [Area; PRESETS.len()],
    pub bottom: f32,
}

impl Panel {
    pub fn new(x: f32, y: f32, w: f32, advanced: bool) -> Self {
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
        let rows = if advanced {
            (Control::ALL.len() - 1).div_ceil(if w >= 550. { 2 } else { 1 })
        } else {
            0
        };
        Self {
            style,
            advanced,
            heading,
            depth,
            browse,
            preview,
            tiles,
            bottom: style.y + 146. + rows as f32 * 38.,
        }
    }

    fn rows(&self) -> impl Iterator<Item = (Control, Area)> {
        let a = self.style;
        let columns = if a.w >= 550. { 2 } else { 1 };
        let width = (a.w + 20.) / columns as f32 - 20.;
        Control::ALL
            .into_iter()
            .filter(|c| *c != Control::Show)
            .take(if self.advanced { Control::ALL.len() } else { 0 })
            .enumerate()
            .map(move |(i, c)| {
                (
                    c,
                    Area::new(
                        a.x + (i % columns) as f32 * (width + 20.),
                        a.y + 146. + (i / columns) as f32 * 38.,
                        width,
                        32.,
                    ),
                )
            })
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
        out.push((Target::Wallpaper(Action::Position), self.picture()));
        out.push((
            Target::Wallpaper(Action::Advanced),
            Area::new(self.style.x + self.style.w - 86., self.style.y, 86., 29.),
        ));
        let a = self.style;
        for (count, y) in [(STYLES.len(), 38.), (3, 105.)] {
            let w = (a.w + 5.) / count as f32;
            for i in 0..count {
                let action = if count == 3 {
                    Action::Show(i as u16)
                } else {
                    Action::Style(i)
                };
                out.push((
                    Target::Wallpaper(action),
                    Area::new(a.x + i as f32 * w, a.y + y, w - 5., 32.),
                ));
            }
        }
        for (control, row) in self.rows() {
            if control.choices().is_empty() {
                out.push((
                    Target::Wallpaper(Action::Slider(control)),
                    Area::new(row.x + row.w - 114., row.y, 82., row.h),
                ));
            }
            for up in [false, true] {
                out.push((
                    Target::Wallpaper(Action::Adjust(control, up)),
                    Area::new(
                        row.x + row.w - if up { 28. } else { 146. },
                        row.y + 2.,
                        28.,
                        28.,
                    ),
                ));
            }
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
        let a = self.style;
        c.text(
            Area::new(a.x, a.y + 75., a.w, 26.),
            "Show on",
            12.,
            p.muted,
            true,
            false,
        );
        for (control, row) in self.rows() {
            let width = row.w - 150.;
            let name = if width < 100. && control == Control::Motion {
                "Motion"
            } else {
                control.name()
            };
            c.text(
                Area::new(row.x, row.y, width, row.h),
                name,
                12.,
                p.text,
                false,
                false,
            );
            c.text(
                Area::new(row.x + row.w - 118., row.y, 90., row.h),
                &control.label(g.options),
                12.,
                p.text,
                true,
                true,
            );
        }
        let preview = self.picture();
        c.fill(preview, 12., p.card);
        if let Some(img) = g.preview.as_ref().or(g.current.as_ref()) {
            c.photo_rounded(preview, img, 12.);
        }
        c.outline_alpha(preview, 12., p.text, 30);
        c.text(
            Area::new(preview.x, preview.y + preview.h + 3., preview.w, 21.),
            if g.status.is_empty() {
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
                Action::Slider(control) => {
                    let (lo, hi) = control.range();
                    let fraction = (control.value(g.options) - lo) as f32 / (hi - lo) as f32;
                    let y = a.y + a.h - 4.;
                    c.fill(Area::new(a.x, y, a.w, 2.), 1., p.field);
                    c.fill(Area::new(a.x, y, a.w * fraction, 2.), 1., p.blue);
                    let r = if hot { 4. } else { 3. };
                    c.fill(
                        Area::new(a.x + a.w * fraction - r, y + 1. - r, 2. * r, 2. * r),
                        r,
                        p.blue,
                    );
                    continue;
                }
                Action::Position => {
                    if hot {
                        c.outline_alpha(a, 12., p.blue, 225);
                    }
                    continue;
                }
                Action::Style(_) | Action::Show(_) | Action::Advanced => {
                    let selected = match action {
                        Action::Style(i) => preset(i, g.options) == g.options,
                        Action::Show(i) => g.options.show == i,
                        _ => g.advanced,
                    };
                    c.fill(a, 8., if hot { p.hover } else { p.field });
                    if selected || hot {
                        c.outline_alpha(a, 8., p.blue, if selected { 255 } else { 120 });
                    }
                    c.text(a, &g.label(action), 11.5, p.text, selected, true);
                    continue;
                }
                Action::Adjust(..) => {
                    c.fill(a, 8., if hot { p.hover } else { p.field });
                    let label = match action {
                        Action::Adjust(_, true) => "+",
                        Action::Adjust(_, false) => "-",
                        _ => unreachable!(),
                    };
                    c.text(a, label, 17., if hot { p.blue } else { p.text }, true, true);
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
    let panel = Panel::new(0., 0., 476., false);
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
