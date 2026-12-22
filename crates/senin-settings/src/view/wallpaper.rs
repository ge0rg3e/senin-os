use super::{App, Area, Canvas, Layout, Palette, Target};
use crate::wallpaper::{Action, PRESETS};

pub(super) struct Panel {
    heading: Area,
    browse: Area,
    preview: Area,
    tiles: [Area; PRESETS.len()],
    pub bottom: f32,
}

impl Panel {
    pub fn new(x: f32, y: f32, w: f32) -> Self {
        let stacked = w < 360.;
        let (heading, browse) = if w < 260. {
            (Area::new(x, y, w, 24.), Area::new(x, y + 30., w, 30.))
        } else {
            (
                Area::new(x, y, w - 154., 30.),
                Area::new(x + w - 144., y, 144., 30.),
            )
        };
        let images = browse.y + browse.h + 10.;
        let count = PRESETS.len() as f32;
        let gap = 10.;
        let preview_w = if stacked { w } else { (w * 0.32).round() };
        let preview = Area::new(x, images, preview_w, (preview_w * 0.5625).round().min(160.));
        let (left, top) = if stacked {
            (x, preview.y + preview.h + 30.)
        } else {
            (x + preview.w + 18., images)
        };
        let tile_w = (x + w - left - (count - 1.) * gap) / count;
        let tile_h = if stacked {
            (tile_w * 0.5625).round()
        } else {
            preview.h
        };
        let tiles = std::array::from_fn(|i| {
            Area::new(left + i as f32 * (tile_w + gap), top, tile_w, tile_h)
        });
        Self {
            heading,
            browse,
            preview,
            tiles,
            bottom: top + tile_h + 24.,
        }
    }

    pub fn controls(&self, app: &App, out: &mut Vec<(Target, Area)>) {
        out.push((Target::Wallpaper(Action::Browse), self.browse));
        for (i, &area) in self
            .tiles
            .iter()
            .take(app.wallpaper.items.len())
            .enumerate()
        {
            out.push((Target::Wallpaper(Action::Pick(i)), area));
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
        let g = &app.wallpaper;
        let preview = self.preview;
        c.fill(preview, 12., p.card);
        if let Some(img) = &g.current {
            c.photo_rounded(preview, img, 12.);
        }
        c.outline_alpha(preview, 12., p.text, 30);
        c.text(
            Area::new(preview.x, preview.y + preview.h + 3., preview.w, 21.),
            if g.status.is_empty() {
                "Current background"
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
                c.text(
                    Area::new(a.x, a.y + a.h + 3., a.w, 21.),
                    item.name,
                    11.5,
                    p.muted,
                    false,
                    true,
                );
            } else {
                c.fill(a, 8., if hot { p.hover } else { p.field });
                c.text(a, &g.label(action), 12., p.text, true, true);
            }
            c.outline_alpha(
                a,
                8.,
                if hot { p.blue } else { p.text },
                if hot { 225 } else { 22 },
            );
        }
    }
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
    for (width, height) in [(376, 285), (707, 527), (1200, 800)] {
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
        assert_eq!(picks.len(), 4);
        for (i, name) in ["Senin", "Lagoon", "Sunset"].iter().enumerate() {
            let action = Action::Pick(i);
            assert!(picks[i + 1].0 == Target::Wallpaper(action));
            assert_eq!(app.wallpaper.label(action), *name);
            assert_eq!(picks[i + 1].1.y, picks[1].1.y);
        }
        let browse = picks[0].1;
        assert!(browse.y >= senin_ui::HEADER_HEIGHT && browse.y + browse.h <= layout.height);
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
