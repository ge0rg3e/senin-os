mod devices;
use super::{
    rounded, Action, Control, Image, LabelStyle, Point, Rectangle, Shell, Size, INSET, MENU,
};
pub(crate) use devices::Change;
mod model;
pub(super) use model::Quick;
const ROW: i32 = 42;
const HEADER: i32 = 59;

fn slider(bounds: Rectangle) -> (i32, i32) {
    (bounds.loc.x + 18, bounds.size.w - 80)
}

impl Shell {
    pub(super) fn dragging_volume(&self) -> bool {
        matches!(self.pressed, Some(Action::Quick(Change::Volume(_))))
    }

    pub(super) fn drag_volume(&mut self, size: Size, x: f64) {
        let Some(panel) = self.quick_bounds(size) else {
            return;
        };
        let Some(control) = self
            .quick_controls(panel.size)
            .into_iter()
            .find(|c| matches!(c.action, Action::Quick(Change::Volume(_))))
        else {
            return;
        };
        let (left, length) = slider(control.bounds);
        let fraction = (x - f64::from(panel.loc.x + left)) / f64::from(length);
        self.quick
            .set_volume((fraction.clamp(0., 1.) * 100.).round() as u16);
        self.quick_image = None;
    }

    pub(super) fn quick_bounds(&self, size: Size) -> Option<Rectangle> {
        if !self.quick.open {
            return None;
        }
        let dock = self.dock_home(size)?;
        let w = 360.min(size.w - 2 * INSET);
        let capacity = ((dock.loc.y - 22 - HEADER - 12) / ROW).min(8);
        let h = HEADER + ROW * (self.quick.row_count() as i32).min(capacity) + 12;
        if capacity < 1 {
            return None;
        }
        Some(Rectangle::new(
            (
                (dock.loc.x + dock.size.w - w).max(INSET),
                dock.loc.y - h - 12,
            )
                .into(),
            (w, h).into(),
        ))
    }

    fn quick_controls(&self, size: Size) -> Vec<Control> {
        let rows = self.quick.rows();
        let count = ((size.h - HEADER - 12) / ROW) as usize;
        let start = self
            .quick
            .row_index(self.quick.selected)
            .saturating_add(1)
            .saturating_sub(count);
        rows.into_iter()
            .enumerate()
            .filter_map(|(index, (change, label))| {
                let row = self.quick.row_index(index);
                if row < start || row >= start + count {
                    return None;
                }
                let (x, width) = match change {
                    Change::Mute(false) => (12, 80),
                    Change::Volume(_) => (98, size.w - 110),
                    _ => (12, size.w - 24),
                };
                Some(Control {
                    action: Action::Quick(change),
                    label,
                    active: index == self.quick.selected,
                    bounds: Rectangle::new(
                        (x, HEADER + (row - start) as i32 * ROW).into(),
                        (width, ROW - 4).into(),
                    ),
                })
            })
            .collect()
    }

    pub(super) fn quick_at(&self, bounds: Rectangle, point: Point<f64>) -> Option<Action> {
        self.quick_controls(bounds.size)
            .into_iter()
            .find(|c| c.bounds.to_f64().contains(point - bounds.loc.to_f64()))
            .map(|c| c.action)
    }

    pub(super) fn quick_scroll(&mut self, amount: f64) {
        if let Some(bounds) = self.quick_bounds(self.size) {
            self.quick
                .scroll(amount > 0., ((bounds.size.h - HEADER - 12) / ROW) as usize);
        }
        self.invalidate();
    }

    pub(super) fn paint_quick(&self, size: Size) -> Image {
        let w = size.w;
        let mut pixels = vec![0; (w * size.h * 4) as usize];
        rounded(
            &mut pixels,
            w,
            Rectangle::from_size(size),
            18,
            self.panel_border(),
        );
        rounded(
            &mut pixels,
            w,
            Rectangle::new((1, 1).into(), (w - 2, size.h - 2).into()),
            17,
            self.dock_material(MENU),
        );
        let title = self.quick.title();
        self.draw_text(
            &mut pixels,
            w,
            Rectangle::new((20, 7).into(), (w - 40, 25).into()),
            title,
            LabelStyle {
                size: 17.,
                color: self.dock_ink([245, 249, 255, 255]),
                centered: false,
            },
        );
        self.draw_text(
            &mut pixels,
            w,
            Rectangle::new((20, 32).into(), (w - 40, 21).into()),
            &self.quick.status(self.network_connected),
            LabelStyle {
                size: 13.,
                color: self.dock_ink([174, 204, 226, 255]),
                centered: false,
            },
        );
        for item in self.quick_controls(size) {
            let hover = self.hover.as_ref() == Some(&item.action);
            let fill = if hover {
                [61, 83, 104, 255]
            } else if item.active {
                [46, 70, 91, 255]
            } else {
                [44, 49, 58, 242]
            };
            let b = item.bounds;
            rounded(&mut pixels, w, b, 10, self.dock_material(fill));
            if item.active {
                rounded(
                    &mut pixels,
                    w,
                    Rectangle::new((b.loc.x + 5, b.loc.y + 10).into(), (3, 18).into()),
                    1,
                    self.dock_ink([144, 203, 251, 255]),
                );
            }
            if let Action::Quick(Change::Volume(volume)) = item.action {
                let (left, length) = slider(b);
                let center = b.loc.y + b.size.h / 2;
                let filled = length * i32::from(volume.min(100)) / 100;
                let accent = self.dock_ink(
                    if self.quick.devices.speaker.as_ref().is_some_and(|s| s.muted) {
                        [158, 165, 175, 255]
                    } else {
                        [144, 203, 251, 255]
                    },
                );
                for (width, color) in [
                    (length, self.dock_material([85, 98, 112, 255])),
                    (filled, accent),
                ] {
                    rounded(
                        &mut pixels,
                        w,
                        Rectangle::new((left, center - 3).into(), (width, 6).into()),
                        3,
                        color,
                    );
                }
                let radius = if self.dragging_volume() || hover {
                    9
                } else {
                    7
                };
                rounded(
                    &mut pixels,
                    w,
                    Rectangle::new(
                        (left + filled - radius, center - radius).into(),
                        (2 * radius, 2 * radius).into(),
                    ),
                    radius,
                    accent,
                );
                self.draw_label(
                    &mut pixels,
                    w,
                    Rectangle::new(
                        (b.loc.x + b.size.w - 52, b.loc.y).into(),
                        (50, b.size.h).into(),
                    ),
                    &item.label,
                    true,
                );
            } else {
                self.draw_label(
                    &mut pixels,
                    w,
                    Rectangle::new(
                        (b.loc.x + 14, b.loc.y).into(),
                        (b.size.w - 20, b.size.h).into(),
                    ),
                    &item.label,
                    b.size.w == 80,
                );
            }
        }
        let total = self.quick.row_count() as i32;
        let shown = (size.h - HEADER - 12) / ROW;
        if total > shown {
            let first = (self.quick.row_index(self.quick.selected) as i32 + 1 - shown).max(0);
            let track = shown * ROW - 4;
            let height = (track * shown / total).max(8);
            let top = HEADER + (track - height) * first / (total - shown);
            rounded(
                &mut pixels,
                w,
                Rectangle::new((w - 8, top).into(), (3, height).into()),
                1,
                self.dock_ink([166, 198, 226, 255]),
            );
        }
        Image::new(size, pixels)
    }
}
