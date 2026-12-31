use super::{
    assets, rounded, Action, Image, Panel, Point, Rectangle, Shell, Size, Task, TaskId, PANEL,
};
use crate::{
    render::Canvas,
    windows::{window_regions, Window},
};
use std::time::{Duration, Instant};

pub(super) struct Hud {
    image: Image,
    highlight: Option<(Action, Image)>,
    until: Option<Instant>,
    selection: Option<TaskId>,
    pressed_close: Option<TaskId>,
    // Card order is retained for pointer hit testing.
    tasks: Vec<TaskId>,
    anchor: Option<i32>,
    pub(super) volume: bool,
    pub(super) group: bool,
}

const VOLUME_GAP: i32 = 12;
const VOLUME_HEIGHT: i32 = 50;
pub(super) const VOLUME_TRAVEL: i32 = VOLUME_HEIGHT + VOLUME_GAP;

pub(super) const PREVIEW_TRAVEL: i32 = 8;
const PREVIEW_CARD: [u8; 4] = [32, 34, 37, 255];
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
        Self::fit(size, pixels, PREVIEW)
    }
    fn fitted_size(size: Size, limit: Size) -> Size {
        let scale = (limit.w as f32 / size.w as f32)
            .min(limit.h as f32 / size.h as f32)
            .min(1.);
        let dim = |v: i32| ((v as f32 * scale).round() as i32).max(1);
        (dim(size.w), dim(size.h)).into()
    }
    fn fit(size: Size, pixels: &[u32], limit: Size) -> Self {
        let target = Self::fitted_size(size, limit);
        let bounds = Rectangle::from_size(target);
        let mut canvas = Canvas::new(target);
        canvas.resample(bounds, bounds, size, pixels, 255);
        Self {
            size: target,
            pixels: canvas.pixels,
        }
    }

    #[cfg(feature = "gbm-backend")]
    pub(crate) fn draw_windows(
        scene: &mut impl crate::render::Scene,
        panel: &Panel<'_>,
        windows: &[Window],
    ) {
        let Some(slots) = panel.image.previews.as_deref() else {
            return;
        };
        for &(id, area) in slots {
            let Some(window) = windows.iter().find(|w| w.id == id) else {
                continue;
            };
            let Some(frame) = &window.peer.frame else {
                continue;
            };
            let size = window
                .peer
                .wayland_view()
                .and_then(|v| v.geometry(frame.size))
                .map_or(frame.size, |g| g.size);
            let target = Self::fitted_size(size, area.size);
            let loc = panel.bounds.loc
                + area.loc
                + ((area.size.w - target.w) / 2, (area.size.h - target.h) / 2).into();
            let bounds = Rectangle::new(loc, target);
            let source = window.surface_bounds(bounds);
            for clip in window_regions(bounds, 7) {
                scene.surface(id, source, frame, clip, panel.opacity);
            }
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

fn close_bounds(card: Rectangle) -> Rectangle {
    let inset = if card.size.w == CARD_W { 8 } else { 2 };
    Rectangle::new(
        (card.loc.x + card.size.w - 28 - inset, card.loc.y + inset).into(),
        (28, 28).into(),
    )
}

fn draw_close(pixels: &mut [u8], stride: i32, card: Rectangle, ink: [u8; 4], hovered: bool) {
    let center = close_bounds(card).loc + (14, 14).into();
    if hovered {
        rounded(
            pixels,
            stride,
            Rectangle::new(center - (11, 11).into(), (22, 22).into()),
            7,
            [196, 53, 61, 255],
        );
    }
    for i in -4..=4 {
        for dy in [i, -i] {
            rounded(
                pixels,
                stride,
                Rectangle::new(center + (i - 1, dy - 1).into(), (2, 2).into()),
                1,
                ink,
            );
        }
    }
}

struct Grid {
    card_size: Size,
    pad: i32,
    gap: i32,
    size: Size,
    columns: usize,
    first: usize,
    count: usize,
}

impl Grid {
    fn new(output: Size, total: usize, selected: usize, group: bool) -> Self {
        let (width, height, pad, gap) = if group {
            (202, 140, 7, 8)
        } else {
            (CARD_W, CARD_H, PAD, GAP)
        };
        let fit = |space: i32, side: i32| ((space - 2 * pad + gap) / (side + gap)).max(1) as usize;
        let capacity = fit(output.w, width) * fit(output.h, height);
        let count = total.min(capacity);
        let first = (selected / capacity * capacity).min(total - count);
        let rows = count.div_ceil(fit(output.w, width));
        let columns = count.div_ceil(rows);
        let extent = |n: usize, side: i32| 2 * pad + n as i32 * (side + gap) - gap;
        Self {
            card_size: (width, height).into(),
            pad,
            gap,
            size: (extent(columns, width), extent(rows, height)).into(),
            columns,
            first,
            count,
        }
    }

    fn card(&self, i: usize) -> Rectangle {
        let (width, height, pad, gap) = (self.card_size.w, self.card_size.h, self.pad, self.gap);
        let row = i / self.columns;
        let cols = (self.count - row * self.columns).min(self.columns);
        let inset = (self.columns - cols) as i32 * (width + gap) / 2;
        let x = pad + inset + (i % self.columns) as i32 * (width + gap);
        let y = pad + row as i32 * (height + gap);
        Rectangle::new((x, y).into(), (width, height).into())
    }
}

impl Shell {
    pub(crate) fn group_open(&self) -> bool {
        self.hud.as_ref().is_some_and(|h| h.group)
    }

    pub(super) fn dismiss_preview(&mut self) {
        self.group_hover_since = None;
        if self.group_open() {
            self.hud = None;
        }
    }

    pub(crate) fn preview_bridge(&self, size: Size, point: Point<f64>) -> bool {
        if !self.group_open() {
            return false;
        }
        let Some(panel) = Self::hud_panel(&self.hud, size) else {
            return false;
        };
        let b = panel.bounds;
        point.x >= b.loc.x as f64
            && point.x < (b.loc.x + b.size.w) as f64
            && point.y >= (b.loc.y + b.size.h) as f64
            && point.y < (size.h - super::HEIGHT + 4) as f64
    }

    pub(crate) fn showing_hud(&self) -> bool {
        self.hud.is_some() || self.keyboard.bounds(self.size).is_some()
    }

    pub(super) fn expire_hud(&mut self) -> bool {
        self.hud
            .take_if(|hud| hud.until.is_some_and(|deadline| Instant::now() >= deadline))
            .is_some()
    }

    pub(super) fn hud_panel(hud: &Option<Hud>, size: Size) -> Option<Panel<'_>> {
        let h = hud.as_ref()?;
        let image = h.highlight.as_ref().map_or(&h.image, |(_, image)| image);
        if size.w < image.size.w || size.h < image.size.h {
            return None;
        }
        let x = (h.anchor.unwrap_or(size.w / 2) - image.size.w / 2).clamp(0, size.w - image.size.w);
        let y = if h.group {
            (size.h - super::HEIGHT - image.size.h - 8).max(0)
        } else if h.volume {
            (size.h - super::HEIGHT - image.size.h - VOLUME_GAP).max(0)
        } else {
            (size.h - image.size.h) / 2
        };
        Some(Panel {
            bounds: Rectangle::new((x, y).into(), image.size),
            image,
            slide_y: 0,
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

    pub(crate) fn show_switcher(&mut self, next: TaskId, output: Size, windows: &[Window]) {
        let tasks = self.tasks.clone();
        let Some(index) = tasks.iter().position(|t| t.window == next) else {
            return;
        };
        self.render_task_grid(&tasks, Some(next), output, windows, index, false);
    }

    pub(super) fn show_group_preview(&mut self, tasks: &[Task], output: Size, windows: &[Window]) {
        if tasks.is_empty() || self.selection().is_some() {
            return;
        }
        self.render_task_grid(tasks, None, output, windows, 0, true);
    }

    pub(crate) fn tracking_preview(&self) -> bool {
        self.group_open() || self.group_hover_since.is_some()
    }

    pub(crate) fn preview_needs_external_frames(&self) -> bool {
        self.hud
            .as_ref()
            .is_some_and(|h| h.group && h.tasks.iter().any(|id| matches!(id, TaskId::X11(_))))
    }

    pub(super) fn refresh_group_preview(&mut self, output: Size, windows: &[Window]) {
        if !self.group_open() {
            return;
        }
        let tasks = self
            .hover
            .as_ref()
            .map(|action| self.grouped_tasks(action))
            .unwrap_or_default();
        if tasks.is_empty() {
            self.dismiss_preview();
        } else {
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
        group: bool,
    ) {
        let grid = Grid::new(output, tasks.len(), index, group);
        let anchor = self
            .dock_buttons(output)
            .iter()
            .position(|b| Some(&b.action) == self.hover.as_ref())
            .filter(|_| group)
            .map(|i| {
                let b = Self::dock_button_bounds(self.taskbar_start(output), i);
                b.loc.x + b.size.w / 2
            });
        let w = grid.size.w;
        let mut pixels = self.glass(grid.size);
        #[cfg(feature = "gbm-backend")]
        let mut previews = Vec::new();
        for (i, task) in tasks.iter().skip(grid.first).take(grid.count).enumerate() {
            let card = grid.card(i);
            let selected = selected == Some(task.window);
            let (x, y) = (card.loc.x, card.loc.y);
            if group {
                rounded(&mut pixels, w, card, 12, self.dock_material(PREVIEW_CARD));
            } else {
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
            }
            let area = if group {
                Rectangle::new(
                    (x + 5, y + 32).into(),
                    (card.size.w - 10, card.size.h - 37).into(),
                )
            } else {
                Rectangle::new((x + 12, y + 42).into(), PREVIEW)
            };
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
                    .and_then(|win| win.peer.frame.as_ref().map(|frame| (id, frame))),
                TaskId::X11(_) => None,
            };
            match (native, task.preview.as_deref()) {
                #[cfg(feature = "gbm-backend")]
                (Some((id, frame)), _) if frame.imported.is_some() => previews.push((id, area)),
                (Some((_, frame)), _) if !frame.pixels.is_empty() => {
                    Preview::fit(frame.size, &frame.pixels, area.size).draw(&mut pixels, w, area);
                }
                (_, Some(preview)) => {
                    if preview.size.w > area.size.w || preview.size.h > area.size.h {
                        Preview::fit(preview.size, &preview.pixels, area.size).draw(
                            &mut pixels,
                            w,
                            area,
                        );
                    } else {
                        preview.draw(&mut pixels, w, area);
                    }
                }
                _ => {
                    let (size, icon) = tile.map_or((assets::STATUS_SIZE, assets::LOGO), |image| {
                        (assets::TILE_SIZE, image)
                    });
                    assets::draw(
                        &mut pixels,
                        w,
                        x + (card.size.w - size) / 2,
                        area.loc.y + (area.size.h - size) / 2,
                        size,
                        icon,
                    );
                }
            }
            let title_y = close_bounds(card).loc.y + 14;
            let icon_x = if group { x + 5 } else { x + 12 };
            if let Some(icon) = tile {
                assets::task_icon(&mut pixels, w, icon_x, title_y - 13, icon);
            } else {
                assets::draw(
                    &mut pixels,
                    w,
                    icon_x + 3,
                    title_y - 10,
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
            let minimized = !group && task.minimized;
            let title_end = close_bounds(card).loc.x - if minimized { 24 } else { 4 };
            self.draw_label(
                &mut pixels,
                w,
                Rectangle::new(
                    (icon_x + 32, title_y - 13).into(),
                    (title_end - icon_x - 32, 26).into(),
                ),
                title,
                false,
            );
            draw_close(
                &mut pixels,
                w,
                card,
                self.dock_ink([196, 198, 202, 255]),
                false,
            );
            if minimized {
                rounded(
                    &mut pixels,
                    w,
                    Rectangle::new((title_end + 5, title_y).into(), (12, 2).into()),
                    1,
                    self.dock_ink([185, 186, 188, 255]),
                );
            }
        }
        let image = Image::new(grid.size, pixels);
        #[cfg(feature = "gbm-backend")]
        let image = Image {
            previews: (!previews.is_empty()).then(|| previews.into()),
            ..image
        };
        self.hud = Some(Hud {
            highlight: None,
            pressed_close: None,
            image,
            until: None,
            anchor,
            selection: selected,
            tasks: tasks.iter().map(|task| task.window).collect(),
            volume: false,
            group,
        });
    }

    pub(crate) fn highlight_preview(&mut self, size: Size, point: Point<f64>) -> bool {
        let group = self.group_open();
        if !group && self.selection().is_none() {
            return false;
        }
        let hit = self
            .hud_target(size, point)
            .filter(|(action, _)| group || matches!(action, Action::CloseWindow(_)));
        let accent = self.accent();
        let [red, green, blue, _] = self.dock_material(PREVIEW_CARD);
        let hud = self.hud.as_mut().unwrap();
        if hud.highlight.as_ref().map(|(action, _)| action)
            == hit.as_ref().map(|(action, _)| action)
        {
            return false;
        }
        // Keep the original thumbnails intact. Only rebuild the highlighted
        // image when entering another card or its close button.
        hud.highlight = hit.map(|(action, card)| {
            let stride = hud.image.size.w;
            let mut pixels = (*hud.image.bgra).clone();
            let close = matches!(action, Action::CloseWindow(_));
            let (w, h) = (card.size.w, card.size.h);
            let [r, g, b, _] = accent;
            if group {
                for y in 0..h {
                    for x in 0..w {
                        let dx = 12 - x.min(w - 1 - x);
                        let dy = 12 - y.min(h - 1 - y);
                        let outer = super::corner_coverage(12, dx, dy);
                        let inner = if dx >= 12 || dy >= 12 {
                            0
                        } else {
                            super::corner_coverage(11, dx, dy)
                        };
                        let start = ((stride * (card.loc.y + y) + card.loc.x + x) * 4) as usize;
                        // Tint the card material, leaving the title, icon and preview untouched.
                        let fill = if pixels[start..start + 3] == [blue, green, red] {
                            inner / 12
                        } else {
                            0
                        };
                        let alpha = (outer - inner) * 3 / 4 + fill;
                        for (dst, src) in pixels[start..start + 3].iter_mut().zip([b, g, r]) {
                            *dst = ((u16::from(*dst) * (255 - alpha) + u16::from(src) * alpha)
                                / 255) as u8;
                        }
                    }
                }
            }
            if close {
                draw_close(&mut pixels, stride, card, [255; 4], true);
            }
            (
                action,
                Image {
                    #[cfg(feature = "gbm-backend")]
                    previews: hud.image.previews.clone(),
                    ..Image::new(hud.image.size, pixels)
                },
            )
        });
        true
    }

    pub(crate) fn switcher_click(
        &mut self,
        size: Size,
        point: Point<f64>,
        pressed: bool,
    ) -> Option<Action> {
        let hit = self.hud_hit(size, point);
        let hud = self.hud.as_mut()?;
        if pressed {
            if let Some(Action::CloseWindow(id)) = hit {
                hud.pressed_close = Some(id);
                return None;
            }
            self.take_selection();
            return hit;
        }
        let id = hud.pressed_close.take()?;
        hit.filter(|action| *action == Action::CloseWindow(id))
    }

    pub(crate) fn hud_hit(&self, size: Size, point: Point<f64>) -> Option<Action> {
        self.hud_target(size, point).map(|(action, _)| action)
    }

    fn hud_target(&self, size: Size, point: Point<f64>) -> Option<(Action, Rectangle)> {
        let hud = self.hud.as_ref()?;
        let panel = Self::hud_panel(&self.hud, size)?;
        if !panel.bounds.to_f64().contains(point) {
            return None;
        }
        let grid = Grid::new(
            size,
            hud.tasks.len(),
            hud.tasks
                .iter()
                .position(|id| Some(*id) == hud.selection)
                .unwrap_or(0),
            hud.group,
        );
        let mut local = point - panel.bounds.loc.to_f64();
        if hud.group {
            local.y -= self.preview_motion.offset(PREVIEW_TRAVEL) as f64;
        }
        (0..grid.count)
            .find(|index| grid.card(*index).to_f64().contains(local))
            .map(|index| {
                let id = hud.tasks[grid.first + index];
                let card = grid.card(index);
                let action = if close_bounds(card).to_f64().contains(local) {
                    Action::CloseWindow(id)
                } else {
                    Action::Window(id)
                };
                (action, card)
            })
    }

    pub(super) fn show_volume(&mut self, mic: bool, volume: u16, muted: bool) {
        // Never replace an active Alt+Tab selection.
        if self.selection().is_some() {
            return;
        }
        use senin_ui::{Area, BG, TEAL, TEXT};
        let size: Size = (258, VOLUME_HEIGHT).into();
        if self.menu_fonts.is_none() {
            self.menu_fonts = senin_ui::Fonts::load().ok();
        }
        let Some(fonts) = self.menu_fonts.as_ref() else {
            return;
        };
        let Some(pixmap) = tiny_skia::Pixmap::new(size.w as u32, size.h as u32) else {
            return;
        };
        let mut c = senin_ui::Canvas::new(pixmap, 1., fonts);
        c.appearance(self.settings());
        let card = Area::new(0., 0., size.w as f32, size.h as f32);
        c.fill(card, 18., BG);
        c.outline_alpha(card, 18., TEXT, 34);
        c.audio_icon(26., 25., 21., mic, muted, TEXT);
        c.fill_alpha(Area::new(50., 22., 142., 6.), 3., TEXT, 45);
        if !muted && volume > 0 {
            let width = (1.42 * f32::from(volume.min(100))).max(3.);
            c.fill(Area::new(50., 22., width, 6.), 3., TEAL);
        }
        let value = if muted {
            "Muted".into()
        } else {
            format!("{volume}%")
        };
        c.text(
            Area::new(197., 0., 55., 50.),
            &value,
            12.5,
            TEXT,
            true,
            true,
        );
        self.hud = Some(Hud {
            highlight: None,
            pressed_close: None,
            image: super::start::image(size, c),
            until: Some(Instant::now() + Duration::from_millis(1100)),
            selection: None,
            tasks: Vec::new(),
            anchor: None,
            volume: true,
            group: false,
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
    fn compact_grid_reserves_a_close_target_on_each_card() {
        let grid = Grid::new((1280, 720).into(), 3, 0, true);
        assert_eq!(grid.size, (636, 154).into());
        for index in 0..3 {
            let card = grid.card(index);
            let close = close_bounds(card);
            assert_eq!(card.intersection(close), Some(close));
            assert_eq!(close.loc.x + close.size.w, card.loc.x + card.size.w - 2);
            assert_eq!(close.loc.y, card.loc.y + 2);
        }
    }

    #[test]
    fn every_selection_is_visible_and_each_row_is_centered() {
        for size in [(640, 480), (1280, 800), (1920, 1080)] {
            let output: Size = size.into();
            for total in 1..36 {
                for selected in 0..total {
                    let grid = Grid::new(output, total, selected, false);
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

#[test]
#[ignore = "requires installed desktop fonts and wallpaper"]
fn grouped_hover_switch_and_close_target() {
    let mut shell = Shell::new(
        std::path::Path::new("../../distro/common/background.png"),
        false,
    )
    .unwrap();
    let size: Size = (1280, 720).into();
    shell.size = size;
    let tasks = (1..=3)
        .map(|id| Task {
            tabs: Default::default(),
            window: TaskId::X11(id),
            preview: Some(std::sync::Arc::new(Preview::new(
                (640, 400).into(),
                &vec![0x203045; 640 * 400],
            ))),
            app: Some(if id == 3 {
                super::App::Files
            } else {
                super::App::Terminal
            }),
            title: format!("Terminal {id}"),
            class: None,
            icon: None,
            minimized: false,
            active: false,
        })
        .collect();
    shell.update_tasks(tasks, &[], size);
    let at = |app| {
        let c = shell
            .dock_controls(size)
            .into_iter()
            .find(|c| c.action == Action::DockApp(app))
            .unwrap();
        Point::<f64>::from(((c.bounds.loc.x + 18) as f64, 698.))
    };
    let terminal = at(super::App::Terminal);
    let files = at(super::App::Files);
    shell.motion(size, terminal);
    let now = Instant::now();
    assert!(!shell.advance_group_preview(now + Duration::from_millis(300), &[]));
    assert!(shell.advance_group_preview(now + Duration::from_millis(450), &[]));
    let panel = Shell::hud_panel(&shell.hud, size).unwrap();
    let bounds = panel.bounds;
    assert_eq!(bounds.size, (426, 154).into());
    shell.motion(size, (terminal.x, 672.).into());
    assert!(shell.group_open());
    let original = Shell::hud_panel(&shell.hud, size).unwrap().image.clone();
    let first = bounds.loc.to_f64() + (60., 80.).into();
    assert!(shell.motion(size, first));
    assert!(matches!(
        shell.hud_hit(size, first),
        Some(Action::Window(TaskId::X11(1)))
    ));
    let hovered = Shell::hud_panel(&shell.hud, size).unwrap().image.clone();
    assert_ne!(original.id, hovered.id);
    let at = |image: &Image, x: usize, y: usize| {
        let start = (y * image.size.w as usize + x) * 4;
        image.bgra[start..start + 4].to_vec()
    };
    assert_ne!(at(&original, 7, 70), at(&hovered, 7, 70));
    assert_eq!(at(&original, 217, 70), at(&hovered, 217, 70));
    assert_eq!(at(&original, 60, 80), at(&hovered, 60, 80));
    shell.motion(size, first + (1., 1.).into());
    assert_eq!(
        Shell::hud_panel(&shell.hud, size).unwrap().image.id,
        hovered.id
    );
    assert!(shell.motion(size, bounds.loc.to_f64() + (213., 80.).into()));
    assert_eq!(
        Shell::hud_panel(&shell.hud, size).unwrap().image.id,
        original.id
    );
    let point = bounds.loc.to_f64() + (405., 21.).into();
    assert!(shell.motion(size, point));
    let close = Shell::hud_panel(&shell.hud, size).unwrap().image;
    assert_eq!(at(close, 403, 16), [61, 53, 196, 255]);
    assert_eq!(at(close, 7, 70), at(&original, 7, 70));
    shell.click(size, point, true, true);
    assert!(matches!(
        shell.click(size, point, false, true).1,
        Some(Action::CloseWindow(TaskId::X11(2)))
    ));
    shell.motion(size, files);
    let now = Instant::now();
    assert!(!shell.advance_group_preview(now + Duration::from_millis(300), &[]));
    assert!(shell.advance_group_preview(now + Duration::from_millis(450), &[]));
    shell.motion(size, terminal);
    assert!(!shell.group_open());
    assert!(shell.advance_group_preview(Instant::now() + Duration::from_secs(1), &[]));
    shell.motion(size, (0., 200.).into());
    assert!(!shell.group_open());
}

#[test]
#[ignore = "requires installed desktop fonts and wallpaper"]
fn volume_repeats_and_reverses_behind_taskbar() {
    let mut shell = Shell::new(
        std::path::Path::new("../../distro/common/background.png"),
        false,
    )
    .unwrap();
    let size: Size = (1280, 720).into();
    shell.size = size;
    shell.show_volume(false, 85, false);
    let start = Instant::now();
    shell.advance_panel(start, false);
    let mid = start + Duration::from_millis(65);
    shell.advance_panel(mid, false);
    let y = shell.panels(size)[0].bounds.loc.y;
    assert!((size.h - super::HEIGHT - VOLUME_TRAVEL + 1..size.h - super::HEIGHT).contains(&y));
    shell.show_volume(true, 90, true);
    shell.advance_panel(mid, false);
    assert_eq!(shell.panels(size)[0].bounds.loc.y, y);
    shell.hud = None;
    shell.advance_panel(mid, false);
    assert_eq!(shell.panels(size)[0].bounds.loc.y, y);
    for step in 1..=30 {
        shell.advance_panel(mid + Duration::from_millis(step * 16), false);
    }
    assert_eq!(shell.panels(size)[0].bounds.loc.y, size.h - super::HEIGHT);
}
