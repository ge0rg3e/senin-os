use super::{
    assets, rounded, Action, Image, Panel, Point, Rectangle, Shell, Size, Task, TaskId, PANEL,
};
use crate::{
    render::Canvas,
    windows::{window_regions, Window},
};
use std::time::{Duration, Instant};

pub(crate) const SPACES: u8 = 4;
pub(super) struct Hud {
    image: Image,
    until: Option<Instant>,
    selection: Option<TaskId>,
    // Card order is retained for taskbar hover clicks.
    tasks: Vec<TaskId>,
    bottom: bool,
    pub(super) group: bool,
    preview_requested: bool,
}

const CARD_W: i32 = 264;
const CARD_H: i32 = 198;
const GAP: i32 = 10;
const PAD: i32 = 14;
const PREVIEW: Size = Size {
    w: CARD_W - 24,
    h: CARD_H - 54,
};

#[derive(PartialEq, Eq)]
pub(crate) struct Preview {
    size: Size,
    pixels: Vec<u32>,
}

impl Preview {
    // Scale only the client surface, never the desktop behind or above it.
    pub fn new(size: Size, pixels: &[u32]) -> Self {
        let scale = (PREVIEW.w as f32 / size.w as f32)
            .min(PREVIEW.h as f32 / size.h as f32)
            .min(1.);
        let dim = |v: i32| ((v as f32 * scale).round() as i32).max(1);
        let target = (dim(size.w), dim(size.h)).into();
        let bounds = Rectangle::from_size(target);
        let mut canvas = Canvas::new(target);
        canvas.resample(bounds, bounds, size, pixels, 255);
        Self {
            size: target,
            pixels: canvas.pixels,
        }
    }

    fn draw(&self, pixels: &mut [u8], stride: i32, area: Rectangle) {
        let offset = (
            (area.size.w - self.size.w) / 2,
            (area.size.h - self.size.h) / 2,
        );
        for strip in window_regions(Rectangle::from_size(self.size), 7) {
            for y in strip.loc.y..strip.loc.y + strip.size.h {
                let src = (y * self.size.w + strip.loc.x) as usize;
                let dst =
                    (((area.loc.y + offset.1 + y) * stride + area.loc.x + offset.0 + strip.loc.x)
                        * 4) as usize;
                let len = strip.size.w as usize;
                for (out, color) in pixels[dst..dst + 4 * len]
                    .chunks_exact_mut(4)
                    .zip(&self.pixels[src..src + len])
                {
                    out.copy_from_slice(&(color | 0xff000000).to_le_bytes());
                }
            }
        }
    }
}

struct Grid {
    size: Size,
    columns: usize,
    first: usize,
    count: usize,
}

impl Grid {
    fn new(output: Size, total: usize, selected: usize) -> Self {
        let fit = |space: i32, side: i32| ((space - 2 * PAD + GAP) / (side + GAP)).max(1) as usize;
        let capacity = fit(output.w, CARD_W) * fit(output.h, CARD_H);
        let count = total.min(capacity);
        let first = (selected / capacity * capacity).min(total - count);
        let rows = count.div_ceil(fit(output.w, CARD_W));
        let columns = count.div_ceil(rows);
        let extent = |n: usize, side: i32| 2 * PAD + n as i32 * (side + GAP) - GAP;
        Self {
            size: (extent(columns, CARD_W), extent(rows, CARD_H)).into(),
            columns,
            first,
            count,
        }
    }

    fn card(&self, i: usize) -> Rectangle {
        let row = i / self.columns;
        let cols = (self.count - row * self.columns).min(self.columns);
        let inset = (self.columns - cols) as i32 * (CARD_W + GAP) / 2;
        let x = PAD + inset + (i % self.columns) as i32 * (CARD_W + GAP);
        let y = PAD + row as i32 * (CARD_H + GAP);
        Rectangle::new((x, y).into(), (CARD_W, CARD_H).into())
    }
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
        let y = if hud.as_ref()?.bottom {
            (size.h - super::HEIGHT - image.size.h - 18).max(0)
        } else {
            (size.h - image.size.h) / 2
        };
        Some(Panel {
            bounds: Rectangle::new(((size.w - image.size.w) / 2, y).into(), image.size),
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

    pub(crate) fn cycle(
        &mut self,
        focused: Option<TaskId>,
        backwards: bool,
        output: Size,
        windows: &[Window],
    ) {
        if let Some(next) = self.next_window(self.selection().or(focused), backwards) {
            self.show_switcher(next, output, windows);
        }
    }

    pub(super) fn show_switcher(&mut self, next: TaskId, output: Size, windows: &[Window]) {
        let tasks = self.tasks.clone();
        let Some(index) = tasks.iter().position(|t| t.window == next) else {
            return;
        };
        self.render_task_grid(&tasks, Some(next), output, windows, index, None);
    }

    pub(super) fn show_group_preview(&mut self, tasks: &[Task], output: Size, windows: &[Window]) {
        if tasks.is_empty() || self.selection().is_some() {
            return;
        }
        self.render_task_grid(
            tasks,
            None,
            output,
            windows,
            0,
            Some(Duration::from_secs(8)),
        );
    }

    pub(crate) fn take_group_preview_refresh(&mut self) -> bool {
        let Some(hud) = self.hud.as_mut().filter(|hud| hud.group) else {
            return false;
        };
        if hud.preview_requested {
            return false;
        }
        hud.preview_requested = true;
        true
    }

    pub(crate) fn refresh_group_preview(&mut self, output: Size, windows: &[Window]) {
        let Some(hud) = self.hud.as_ref().filter(|hud| hud.group) else {
            return;
        };
        let ids = hud.tasks.clone();
        let tasks: Vec<_> = ids
            .into_iter()
            .filter_map(|id| self.tasks.iter().find(|task| task.window == id).cloned())
            .collect();
        if tasks.iter().any(|task| task.preview.is_some()) {
            self.show_group_preview(&tasks, output, windows);
        }
    }

    fn render_task_grid(
        &mut self,
        tasks: &[Task],
        selected: Option<TaskId>,
        output: Size,
        windows: &[Window],
        index: usize,
        until: Option<Duration>,
    ) {
        let grid = Grid::new(output, tasks.len(), index);
        let w = grid.size.w;
        let mut pixels = self.glass(grid.size);
        for (i, task) in tasks.iter().skip(grid.first).take(grid.count).enumerate() {
            let card = grid.card(i);
            let selected = selected == Some(task.window);
            let (x, y) = (card.loc.x, card.loc.y);
            let outline = if selected {
                self.accent()
            } else {
                self.dock_material([59, 60, 63, 255])
            };
            rounded(&mut pixels, w, card, 14, outline);
            let pad = if selected { 2 } else { 1 };
            let inner = Rectangle::new(
                (x + pad, y + pad).into(),
                (CARD_W - 2 * pad, CARD_H - 2 * pad).into(),
            );
            let fill = if selected {
                [51, 52, 55, 255]
            } else {
                [36, 37, 39, 255]
            };
            rounded(&mut pixels, w, inner, 14 - pad, self.dock_material(fill));

            let area = Rectangle::new((x + 12, y + 12).into(), PREVIEW);
            let tile = self
                .installed_for(task)
                .and_then(|app| app.icon.as_deref())
                .or(task.icon.as_deref())
                .or_else(|| {
                    task.app.and_then(|app| {
                        assets::tile(&Action::App(app), self.browser_icon.as_deref())
                    })
                });
            let native = match task.window {
                TaskId::Native(id) => windows
                    .iter()
                    .find(|win| win.id == id)
                    .and_then(|win| win.peer.frame.as_ref())
                    .map(|frame| Preview::new(frame.size, &frame.pixels)),
                TaskId::X11(_) => None,
            };
            if let Some(preview) = native.as_ref().or(task.preview.as_deref()) {
                preview.draw(&mut pixels, w, area);
            } else {
                let (size, icon) = tile.map_or((assets::STATUS_SIZE, assets::LOGO), |image| {
                    (assets::TILE_SIZE, image)
                });
                assets::draw(
                    &mut pixels,
                    w,
                    x + (CARD_W - size) / 2,
                    area.loc.y + (PREVIEW.h - size) / 2,
                    size,
                    icon,
                );
            }
            let bottom = y + CARD_H - 24;
            if let Some(icon) = tile {
                assets::task_icon(&mut pixels, w, x + 12, bottom - 13, icon);
            } else {
                assets::draw(
                    &mut pixels,
                    w,
                    x + 15,
                    bottom - 10,
                    assets::STATUS_SIZE,
                    assets::start_logo(self.preferences.current.light_theme),
                );
            }
            let title = if task.title.trim().is_empty() {
                task.app
                    .map(super::App::name)
                    .or(task.class.as_deref())
                    .unwrap_or("Window")
            } else {
                &task.title
            };
            let reserve = if task.minimized { 32 } else { 12 };
            self.draw_label(
                &mut pixels,
                w,
                Rectangle::new(
                    (x + 44, bottom - 13).into(),
                    (CARD_W - 44 - reserve, 26).into(),
                ),
                title,
                false,
            );
            if task.minimized {
                rounded(
                    &mut pixels,
                    w,
                    Rectangle::new((x + CARD_W - 25, bottom).into(), (12, 2).into()),
                    1,
                    self.dock_ink([185, 186, 188, 255]),
                );
            }
        }
        self.hud = Some(Hud {
            image: Image::new(grid.size, pixels),
            until: until.map(|duration| Instant::now() + duration),
            selection: selected,
            tasks: tasks.iter().map(|task| task.window).collect(),
            bottom: until.is_some(),
            group: until.is_some(),
            preview_requested: false,
        });
    }

    pub(crate) fn hud_hit(&self, size: Size, point: Point<f64>) -> Option<TaskId> {
        let hud = self.hud.as_ref()?;
        let panel = Self::hud_panel(&self.hud, size)?;
        if !panel.bounds.to_f64().contains(point) {
            return None;
        }
        let grid = Grid::new(size, hud.tasks.len(), 0);
        let local = point - panel.bounds.loc.to_f64();
        (0..grid.count)
            .find(|index| grid.card(*index).to_f64().contains(local))
            .and_then(|index| hud.tasks.get(grid.first + index).copied())
    }

    pub(super) fn show_volume(&mut self, mic: bool, volume: u16, muted: bool) {
        // Never replace an active Alt+Tab selection.
        if self.selection().is_some() {
            return;
        }
        let size = (224, 68).into();
        let mut pixels = self.glass(size);
        let label = if mic { "Microphone" } else { "Volume" };
        let value = if muted {
            "Muted".into()
        } else {
            format!("{volume}%")
        };
        self.draw_label(
            &mut pixels,
            224,
            Rectangle::new((0, 8).into(), (224, 26).into()),
            &format!("{label}  {value}"),
            true,
        );
        let track = |w| Rectangle::new((20, 42).into(), (w, 6).into());
        rounded(
            &mut pixels,
            224,
            track(184),
            3,
            self.dock_ink([132, 145, 162, 165]),
        );
        if !muted && volume > 0 {
            rounded(
                &mut pixels,
                224,
                track(i32::from(volume.min(100)) * 184 / 100),
                3,
                self.accent(),
            );
        }
        self.hud = Some(Hud {
            image: Image::new(size, pixels),
            until: Some(Instant::now() + Duration::from_millis(1100)),
            selection: None,
            tasks: Vec::new(),
            bottom: true,
            group: false,
            preview_requested: false,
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
            tasks: Vec::new(),
            bottom: false,
            group: false,
            preview_requested: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_fit_portrait_landscape_and_small_windows() {
        for (source, expected) in [
            ((800, 400), (240, 120)),
            ((400, 800), (72, 144)),
            ((30, 20), (30, 20)),
        ] {
            let frame = vec![0x3487ac; (source.0 * source.1) as usize];
            let preview = Preview::new(source.into(), &frame);
            assert_eq!(preview.size, expected.into());
            assert!(preview.pixels.iter().all(|p| *p == 0x3487ac));
        }
    }

    #[test]
    fn every_selection_is_visible_and_each_row_is_centered() {
        for size in [(640, 480), (1280, 800), (1920, 1080)] {
            let output: Size = size.into();
            for total in 1..36 {
                for selected in 0..total {
                    let grid = Grid::new(output, total, selected);
                    assert!(grid.size.w <= output.w && grid.size.h <= output.h);
                    assert!((grid.first..grid.first + grid.count).contains(&selected));
                    for i in (0..grid.count).step_by(grid.columns) {
                        let first = grid.card(i);
                        let last = grid.card((i + grid.columns).min(grid.count) - 1);
                        assert_eq!(first.loc.x, grid.size.w - last.loc.x - CARD_W);
                        assert!(first.loc.y >= PAD && first.loc.y + CARD_H <= grid.size.h - PAD);
                    }
                }
            }
        }
    }
}
