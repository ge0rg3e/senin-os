use super::{App, Area, Canvas, Layout, Palette, Target};
use crate::wallpaper::Action;

pub(super) fn controls(app: &App, card: Area, out: &mut Vec<(Target, Area)>) {
    let g = &app.wallpaper;
    let (x, w) = (card.x, card.w);
    let mut add = |action, area| out.push((Target::Wallpaper(action), area));
    let button = w.min(144.);
    add(Action::Browse, Area::new(x + w - button, 60., button, 32.));
    let y = (card.h + card.y - 22. - (w / 4. * 0.56).min(88.)).clamp(158., 352.);
    let tw = (w - 30.) / 4.;
    for i in 0..g.items.len() {
        add(
            Action::Pick(i),
            Area::new(x + i as f32 * (tw + 10.), y, tw, (tw * 0.5625).min(88.)),
        );
    }
}

pub(super) fn paint(
    c: &mut Canvas<'_>,
    app: &App,
    layout: &Layout,
    p: &Palette,
    hover: Option<Target>,
) {
    let card = layout.card;
    let (x, w) = (card.x, card.w);
    let g = &app.wallpaper;
    let top = layout.controls.get(1).map_or(352., |(_, a)| a.y);
    let h = (top - 143.).max(1.);
    let preview = Area::new(x, 105., w, h);
    c.fill(preview, 12., p.card);
    if let Some(img) = &g.current {
        c.photo_rounded(preview, img, 12.);
    }
    c.outline_alpha(preview, 12., p.text, 30);
    if w > 242. {
        c.text(
            Area::new(x, 60., w - 154., 32.),
            if g.status.is_empty() {
                "Current background"
            } else {
                &g.status
            },
            12.5,
            p.text,
            true,
            false,
        );
    }
    c.text(
        Area::new(x, top - 32., w, 26.),
        "Senin collection",
        12.5,
        p.text,
        true,
        false,
    );
    for &(target, a) in &layout.controls {
        let Target::Wallpaper(action) = target else {
            continue;
        };
        let hot = hover == Some(target) || app.focus == Some(target) || app.pressed == Some(target);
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
