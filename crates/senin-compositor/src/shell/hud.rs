use super::{assets, rounded, Action, Image, Panel, Rectangle, Shell, Size, TaskId, PANEL};
use std::time::{Duration, Instant};

pub(crate) const SPACES: u8 = 4;
pub(super) struct Hud {
    image: Image,
    until: Option<Instant>,
    selection: Option<TaskId>,
}

impl Shell {
    pub(crate) fn showing_hud(&self) -> bool {
        self.hud.is_some() || self.keyboard.bounds(self.size).is_some()
    }

    pub(super) fn expire_hud(&mut self) -> bool {
        self.hud
            .take_if(|hud| hud.until.is_some_and(|deadline| Instant::now() >= deadline))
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

    pub(super) fn glass(&self, size: Size) -> Vec<u8> {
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

    pub(crate) fn selection(&self) -> Option<TaskId> {
        self.hud.as_ref()?.selection
    }

    pub(crate) fn take_selection(&mut self) -> Option<TaskId> {
        let id = self.selection()?;
        self.hud = None;
        Some(id)
    }

    pub(crate) fn cycle(&mut self, focused: Option<TaskId>, backwards: bool, output: Size) {
        let Some(next) = self.next_window(self.selection().or(focused), backwards) else {
            return;
        };
        let index = self
            .tasks
            .iter()
            .position(|task| task.window == next)
            .unwrap();
        let count = self.tasks.len().min(((output.w - 40) / 72).max(1) as usize);
        let start = index
            .saturating_sub(count / 2)
            .min(self.tasks.len() - count);
        let w = 24 + count as i32 * 72;
        let size = (w, 114).into();
        let mut pixels = self.glass(size);
        for (i, task) in self.tasks.iter().skip(start).take(count).enumerate() {
            let x = 12 + i as i32 * 72;
            if task.window == next {
                rounded(
                    &mut pixels,
                    w,
                    Rectangle::new((x + 3, 11).into(), (66, 66).into()),
                    15,
                    self.accent(),
                );
            }
            if let Some(tile) = task.icon.as_deref().or_else(|| {
                task.app
                    .and_then(|app| assets::tile(&Action::App(app), self.browser_icon.as_deref()))
            }) {
                assets::draw(&mut pixels, w, x + 16, 24, assets::TILE_SIZE, tile);
            } else {
                assets::draw(
                    &mut pixels,
                    w,
                    x + 26,
                    34,
                    assets::STATUS_SIZE,
                    assets::LOGO,
                );
            }
            if task.minimized {
                rounded(
                    &mut pixels,
                    w,
                    Rectangle::new((x + 29, 69).into(), (14, 3).into()),
                    1,
                    self.dock_ink([245; 4]),
                );
            }
        }
        let task = &self.tasks[index];
        let title = if task.title.is_empty() {
            task.app.map_or("Window", super::App::name)
        } else {
            &task.title
        };
        self.draw_label(
            &mut pixels,
            w,
            Rectangle::new((10, 80).into(), (w - 20, 24).into()),
            title,
            true,
        );
        self.hud = Some(Hud {
            image: Image::new(size, pixels),
            until: None,
            selection: Some(next),
        });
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
                self.accent()
            } else {
                self.dock_ink([132, 145, 162, 165])
            };
            rounded(&mut pixels, w, slot, 6, color);
        }
        self.hud = Some(Hud {
            image: Image::new(size, pixels),
            until: Some(Instant::now() + Duration::from_millis(850)),
            selection: None,
        });
    }
}
