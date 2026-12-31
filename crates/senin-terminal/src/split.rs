use crate::{Error, Grid, Session, Terminal};
use senin_display::Configure;
use senin_ui::HEADER_HEIGHT;

#[derive(Clone, Copy, Default)]
pub(super) struct Split {
    pub stacked: bool,
    ratio: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pane {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Pane {
    pub fn full(config: Configure) -> Self {
        Self {
            x: 0,
            y: HEADER_HEIGHT as i32,
            w: config.width as i32,
            h: (config.height as i32 - HEADER_HEIGHT as i32).max(0),
        }
    }

    pub fn local(self, (x, y): (i32, i32)) -> (i32, i32) {
        (x - self.x, y - self.y + HEADER_HEIGHT as i32)
    }

    pub fn contains(self, (x, y): (i32, i32)) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }

    pub fn grid(self, size: crate::CellSize) -> Grid {
        Grid::from_config(
            Configure {
                serial: 0,
                width: self.w as u32,
                height: self.h as u32 + HEADER_HEIGHT as u32,
            },
            size,
        )
    }
}

impl Split {
    pub fn panes(self, config: Configure) -> [Pane; 2] {
        let area = Pane::full(config);
        let (length, min) = if self.stacked {
            (area.h, 90)
        } else {
            (area.w, 144)
        };
        let min = min.min(length / 2);
        let cut =
            ((length as f32 * self.ratio.unwrap_or(0.5)).round() as i32).clamp(min, length - min);
        if self.stacked {
            [
                Pane { h: cut, ..area },
                Pane {
                    y: area.y + cut,
                    h: length - cut,
                    ..area
                },
            ]
        } else {
            [
                Pane { w: cut, ..area },
                Pane {
                    x: cut,
                    w: length - cut,
                    ..area
                },
            ]
        }
    }

    pub fn on_divider(self, config: Configure, point: (i32, i32)) -> bool {
        let [_, b] = self.panes(config);
        Pane::full(config).contains(point)
            && if self.stacked {
                (point.1 - b.y).abs() <= 4
            } else {
                (point.0 - b.x).abs() <= 4
            }
    }
}

impl Terminal {
    // A pair always occupies two adjacent slots. Only its first tab owns
    // the layout, so moving a pair never changes either PTY's identity.
    pub fn pair(&self, i: usize) -> Option<(usize, Split)> {
        if let Some(split) = self.sessions[i].split {
            return Some((i, split));
        }
        let left = i.checked_sub(1)?;
        self.sessions[left].split.map(|split| (left, split))
    }

    pub fn pane(&self, i: usize) -> Pane {
        self.pair(i).map_or_else(
            || Pane::full(self.config),
            |(left, split)| split.panes(self.config)[i - left],
        )
    }

    pub fn visible(&self) -> std::ops::Range<usize> {
        self.pair(self.active)
            .map_or(self.active..self.active + 1, |(left, _)| left..left + 2)
    }

    pub fn layout(&mut self) -> Result<(), Error> {
        for i in 0..self.sessions.len() {
            let grid = self.pane(i).grid(self.size);
            let session = &mut self.sessions[i];
            if session.parser.screen().size() != (grid.rows, grid.cols) {
                session.pty.resize(grid.pty_size())?;
                session.parser.set_size(grid.rows, grid.cols);
            }
        }
        self.selection = None;
        self.selecting = false;
        self.click = None;
        Ok(())
    }

    pub fn join(&mut self, a: usize, b: usize, stacked: bool) -> Result<(), Error> {
        if a == b || self.pair(a).is_some() || self.pair(b).is_some() {
            return Ok(());
        }
        let left = a.min(b);
        let right = a.max(b);
        let other = self.sessions.remove(right);
        self.sessions.insert(left + 1, other);
        self.sessions[left].split = Some(Split {
            stacked,
            ratio: None,
        });
        self.active = if self.active == left { left } else { left + 1 };
        self.layout()
    }

    pub fn toggle_split(&mut self, stacked: bool) -> Result<(), Error> {
        if let Some((left, split)) = self.pair(self.active) {
            self.sessions[left].split = (split.stacked != stacked).then_some(Split {
                stacked,
                ratio: None,
            });
            return self.layout();
        }
        let other = (0..self.sessions.len())
            .filter(|&i| i != self.active && self.pair(i).is_none())
            .min_by_key(|&i| i.abs_diff(self.active));
        let other = if let Some(other) = other {
            other
        } else {
            let new = Session::open(self.next, self.config, self.size, self.tx.clone())?;
            self.next += 1;
            self.sessions.push(new);
            let previous = self.active;
            self.active = self.sessions.len() - 1;
            previous
        };
        self.join(self.active, other, stacked)
    }

    pub fn move_divider(&mut self, (x, y): (i32, i32)) -> Result<(), Error> {
        let Some((left, mut split)) = self.pair(self.active) else {
            return Ok(());
        };
        let area = Pane::full(self.config);
        let (pos, length) = if split.stacked {
            (y - area.y, area.h)
        } else {
            (x, area.w)
        };
        split.ratio = Some((pos as f32 / length.max(1) as f32).clamp(0., 1.));
        self.sessions[left].split = Some(split);
        self.layout()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_coordinates_and_minimums() {
        let config = Configure {
            width: 901,
            height: 621,
            serial: 1,
        };
        for stacked in [false, true] {
            for ratio in [None, Some(0.), Some(1.)] {
                let split = Split { stacked, ratio };
                let [a, b] = split.panes(config);
                assert!(a.w >= 144 && b.w >= 144 && a.h >= 90 && b.h >= 90);
                assert_eq!(a.w * a.h + b.w * b.h, 901 * (621 - HEADER_HEIGHT as i32));
                assert!(!a.contains((b.x, b.y)));
                assert!(split.on_divider(config, (b.x, b.y)));
                assert_eq!(
                    b.grid(Default::default())
                        .link_cell(b.local((b.x + 12, b.y + 6))),
                    Some((0, 0))
                );
                assert!(b
                    .grid(Default::default())
                    .link_cell(b.local((a.x + 12, a.y + 6)))
                    .is_none());
            }
        }
    }
}
