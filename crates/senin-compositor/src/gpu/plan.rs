use super::{NativeTexture, Rectangle, Size};
use crate::render::Glass;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Command {
    Draw {
        texture: NativeTexture,
        // A client may submit new pixels using the same DMA-BUF handle.
        imported_revision: Option<u64>,
        // Imported toolbar pixels can change even when the title does not.
        header_source: Option<(NativeTexture, u64, u32)>,
        bounds: Rectangle,
        uv: [f32; 4],
        color: [f32; 4],
        opaque: bool,
        rounded: Option<(Rectangle, [i32; 4])>,
    },
    Begin(Rectangle, Glass),
    End,
    Lens(Rectangle, Rectangle),
}

// Only discard complete layers. Glass samples its backdrop even when the
// source texture is XRGB. Keep all overlays above the last opaque cover.
pub(super) fn discard_covered(commands: &mut Vec<Command>, output: Size) -> bool {
    let full = Rectangle::from_size(output);
    let mut glass = false;
    let mut first = None;
    for (i, command) in commands.iter().enumerate() {
        match command {
            Command::Begin(..) => glass = true,
            Command::End => glass = false,
            Command::Draw {
                bounds,
                opaque: true,
                rounded: None,
                color,
                ..
            } if !glass && color[3] == 1. && *bounds == full => first = Some(i),
            _ => {}
        }
    }
    if let Some(index) = first {
        commands.drain(..index);
    }
    first.is_some()
}

#[derive(Default)]
pub(super) struct Plan {
    pub previous: Vec<Command>,
    pub refresh: Vec<bool>,
    pub cached: usize,
}

// Keep at most eight snapshots and two screens of mipmapped backdrops.
// Further layers share the scratch texture and always capture their source.
impl Plan {
    pub fn prepare(
        &mut self,
        commands: &[Command],
        updates: &std::collections::HashMap<NativeTexture, Option<Rectangle>>,
        output: Size,
        reset: bool,
    ) -> Option<Rectangle> {
        let full = Rectangle::from_size(output);
        let mut budget = 2 * i64::from(output.w) * i64::from(output.h);
        let mut dirty = reset.then_some(full);
        let mut slots = 0;
        self.refresh.clear();
        for (i, &command) in commands.iter().enumerate() {
            let old = self.previous.get(i).copied();
            let changed = old != Some(command);
            let area = match command {
                Command::Begin(bounds, _) => {
                    let Some(area) = bounds.intersection(full) else {
                        continue;
                    };
                    budget -= i64::from(area.size.w) * i64::from(area.size.h);
                    if budget >= 0 && slots < 8 {
                        slots += 1;
                    }
                    // Capture before accounting for this layer's own content.
                    let refresh = self.refresh.len() >= slots
                        || changed
                        || dirty.is_some_and(|d| d.intersection(area).is_some());
                    self.refresh.push(refresh);
                    refresh.then_some(area)
                }
                Command::Draw {
                    texture, bounds, ..
                } if !changed => updates
                    .get(&texture)
                    .and_then(|patch| patch.unwrap_or(bounds).intersection(bounds)),
                Command::Draw { bounds, .. } => match old {
                    Some(Command::Draw { bounds: prev, .. }) => Some(bounds.union(prev)),
                    _ => Some(full),
                },
                Command::End if !changed => None,
                _ => Some(full),
            };
            // A structural change may remove a layer of arbitrary size.
            if changed
                && !matches!(
                    (command, old),
                    (Command::Draw { .. }, Some(Command::Draw { .. }))
                )
            {
                dirty = Some(full);
            }
            if let Some(area) = area.and_then(|r| r.intersection(full)) {
                dirty = Some(dirty.map_or(area, |d| d.union(area)));
            }
        }
        self.cached = slots;
        if commands.len() != self.previous.len() {
            return Some(full);
        }
        dirty
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    const GLASS: Glass = Glass {
        light: false,
        amount: 255,
    };

    fn draw(id: u32, bounds: Rectangle) -> Command {
        Command::Draw {
            texture: NativeTexture(id.try_into().unwrap()),
            imported_revision: None,
            header_source: None,
            bounds,
            uv: [0., 0., 1., 1.],
            color: [1.; 4],
            opaque: true,
            rounded: None,
        }
    }

    #[test]
    fn fullscreen_cover_keeps_overlays_and_respects_blending() {
        let size = (1920, 1080).into();
        let full = Rectangle::from_size(size);
        let cursor = draw(3, Rectangle::new((10, 20).into(), (24, 24).into()));
        let mut scene = vec![
            draw(1, full),
            Command::Begin(full, GLASS),
            draw(2, full),
            Command::End,
            cursor,
        ];
        discard_covered(&mut scene, size);
        assert_eq!(scene.len(), 5);
        for case in 0..4 {
            let mut game = draw(4, full);
            if let Command::Draw {
                opaque,
                color,
                rounded,
                ..
            } = &mut game
            {
                match case {
                    0 => *opaque = false,
                    1 => color[3] = 0.5,
                    2 => *rounded = Some((full, [8; 4])),
                    _ => {}
                }
            }
            let mut commands = vec![draw(1, full), game, cursor];
            assert_eq!(discard_covered(&mut vec![game, cursor], size), case == 3);
            assert!(discard_covered(&mut commands, size));
            assert_eq!(commands.len(), if case == 3 { 2 } else { 3 });
            assert!(commands.ends_with(&[game, cursor]));
        }
    }

    #[test]
    fn cursor_motion_repairs_only_its_trail_over_an_unchanged_import() {
        let size = (1920, 1080).into();
        let full = Rectangle::from_size(size);
        let cursor = |x| draw(2, Rectangle::new((x, 10).into(), (24, 24).into()));
        let mut frame = draw(1, full);
        if let Command::Draw {
            imported_revision, ..
        } = &mut frame
        {
            *imported_revision = Some(1);
        }
        let mut plan = Plan {
            previous: vec![frame, cursor(10)],
            ..Default::default()
        };
        let updates = HashMap::new();
        assert_eq!(
            plan.prepare(&[frame, cursor(20)], &updates, size, false),
            Some(Rectangle::new((10, 10).into(), (34, 24).into()))
        );
        if let Command::Draw {
            imported_revision, ..
        } = &mut frame
        {
            *imported_revision = Some(2);
        }
        assert_eq!(
            plan.prepare(&[frame, cursor(20)], &updates, size, false),
            Some(full)
        );
    }

    #[test]
    fn only_overlapping_upper_layers_need_new_backdrops() {
        let size = (100, 100).into();
        let lower = Rectangle::from_size(size);
        let upper = Rectangle::new((30, 30).into(), (50, 50).into());
        let commands = [
            Command::Begin(lower, GLASS),
            draw(1, lower),
            Command::End,
            Command::Begin(upper, GLASS),
            draw(2, upper),
            Command::End,
        ];
        let mut plan = Plan::default();
        plan.prepare(&commands, &HashMap::new(), size, true);
        assert_eq!(plan.refresh, [true, true]);
        plan.previous = commands.to_vec();
        let mut updates = HashMap::new();
        let texture = NativeTexture(1.try_into().unwrap());
        let small = Rectangle::from_size((4, 4).into());
        updates.insert(texture, Some(small));
        assert_eq!(plan.prepare(&commands, &updates, size, false), Some(small));
        assert_eq!(plan.refresh, [false, false]);
        updates.insert(
            texture,
            Some(Rectangle::new((50, 50).into(), (2, 2).into())),
        );
        assert_eq!(plan.prepare(&commands, &updates, size, false), Some(upper));
        assert_eq!(plan.refresh, [false, true]);
        plan.prepare(&commands, &HashMap::new(), size, true);
        assert_eq!(plan.refresh, [true, true]);
    }

    #[test]
    fn moving_layers_and_scratch_storage_require_recapture() {
        let size = (100, 100).into();
        let mut commands = [Command::Begin(Rectangle::from_size(size), GLASS); 3];
        let mut plan = Plan {
            previous: commands.to_vec(),
            ..Default::default()
        };
        plan.prepare(&commands, &HashMap::new(), size, false);
        assert_eq!(plan.cached, 2);
        assert_eq!(plan.refresh, [false, false, true]);
        commands[1] = Command::Begin(Rectangle::new((20, 0).into(), size), GLASS);
        plan.prepare(&commands, &HashMap::new(), size, false);
        assert_eq!(plan.refresh, [false, true, true]);
    }
}

// A recycled back buffer may be several swaps older than the front buffer.
// Keep logical changes, not cumulative repairs, to avoid growing the union forever.
#[derive(Default)]
pub(super) struct DamageHistory([Option<Rectangle>; 3]);

impl DamageHistory {
    pub fn repair(&mut self, age: usize, damage: Rectangle, full: Rectangle) -> Rectangle {
        let mut repair = damage;
        if age == 0 || age > self.0.len() + 1 {
            repair = full;
        } else {
            for old in &self.0[..age - 1] {
                repair = old.map_or(full, |area| repair.union(area));
            }
        }
        if damage == full {
            self.0.fill(None);
        }
        self.0.rotate_right(1);
        self.0[0] = Some(damage);
        repair
    }
}

#[test]
fn recycled_buffers_include_intervening_changes_only() {
    let full = Rectangle::from_size((100, 100).into());
    let a = Rectangle::from_size((10, 10).into());
    let b = Rectangle::new((30, 30).into(), (10, 10).into());
    let mut history = DamageHistory::default();
    assert_eq!(history.repair(0, a, full), full);
    assert_eq!(history.repair(2, b, full), a.union(b));
    assert_eq!(history.repair(2, b, full), b);
    assert_eq!(history.repair(1, a, full), a);
    assert_eq!(history.repair(3, a, full), a.union(b));
    assert_eq!(history.repair(7, b, full), full);
}
