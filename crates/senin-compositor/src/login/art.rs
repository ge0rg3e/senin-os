use super::{rect, Clock, Layout, Rectangle, Scene};
use crate::shell::login_logo;
use senin_ui::{Area, Canvas, Fonts};
use std::sync::OnceLock;
use tiny_skia::Pixmap;

pub(super) const WHITE: u32 = 0xf7f8ff;
pub(super) const AMBER: u32 = 0xffc270;

pub(super) fn paint(
    scene: &mut impl Scene,
    bounds: Rectangle,
    draw: impl FnOnce(&mut Canvas<'_>, Area),
) {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| Fonts::load().expect("login UI fonts"));
    let size = bounds.size;
    let Some(pixmap) = Pixmap::new(size.w as u32, size.h as u32) else {
        return;
    };
    let mut canvas = Canvas::new(pixmap, 1., fonts);
    draw(&mut canvas, Area::new(0., 0., size.w as f32, size.h as f32));
    scene.overlay(bounds, &crate::shell::ui_image(size, canvas), 255);
}

pub(super) fn footer(scene: &mut impl Scene, layout: &Layout, clock: Option<Clock>) {
    let (x, y) = (layout.pad, layout.footer_y);
    scene.overlay(rect(x, y + 10, 20, 20), login_logo(), 255);
    if let Some(clock) = clock.filter(|_| layout.output.w >= 310) {
        let label = if layout.output.w >= 540 {
            format!("{}   ·   {}", clock.time_24h(), clock.login_date())
        } else {
            clock.time_24h()
        };
        paint(scene, rect(x + 32, y, 265, 40), |c, a| {
            c.text(a, &label, 13., WHITE, false, false);
        });
    }
}
