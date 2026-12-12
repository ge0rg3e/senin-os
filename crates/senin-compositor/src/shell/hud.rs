use super::{rounded, Image, Panel, Rectangle, Shell, Size, PANEL};
use std::time::{Duration, Instant};

pub(crate) const SPACES: u8 = 4;
pub(super) struct Hud {
    image: Image,
    until: Instant,
}

impl Shell {
    pub(crate) fn showing_hud(&self) -> bool {
        self.hud.is_some()
    }

    pub(super) fn expire_hud(&mut self) -> bool {
        self.hud
            .take_if(|hud| Instant::now() >= hud.until)
            .is_some()
    }

    pub(super) fn hud_panel(hud: &Option<Hud>, size: Size) -> Option<Panel<'_>> {
        let image = &hud.as_ref()?.image;
        if size.w < image.size.w || size.h < image.size.h {
            return None;
        }
        Some(Panel {
            bounds: Rectangle::new(
                ((size.w - image.size.w) / 2, (size.h - image.size.h) / 2).into(),
                image.size,
            ),
            image,
            opacity: 255,
        })
    }

    fn glass(&self, size: Size) -> Vec<u8> {
        let mut pixels = vec![0; (size.w * size.h * 4) as usize];
        rounded(
            &mut pixels,
            size.w,
            Rectangle::from_size(size),
            20,
            self.panel_border(),
        );
        rounded(
            &mut pixels,
            size.w,
            Rectangle::new((1, 1).into(), (size.w - 2, size.h - 2).into()),
            19,
            self.dock_material(PANEL),
        );
        pixels
    }

    pub(crate) fn show_space(&mut self, current: u8) {
        let w = 18 + i32::from(SPACES) * 38;
        let size = (w, 76).into();
        let mut pixels = self.glass(size);
        self.draw_label(
            &mut pixels,
            w,
            Rectangle::new((0, 9).into(), (w, 26).into()),
            &format!("Desktop {}", current + 1),
            true,
        );
        for i in 0..SPACES {
            let slot = Rectangle::new((13 + 38 * i32::from(i), 41).into(), (30, 20).into());
            let color = if i == current {
                [53, 139, 255, 255]
            } else {
                self.dock_ink([132, 145, 162, 165])
            };
            rounded(&mut pixels, w, slot, 6, color);
        }
        self.hud = Some(Hud {
            image: Image::new(size, pixels),
            until: Instant::now() + Duration::from_millis(850),
        });
    }
}
