use std::{io, io::Write, time::Instant};

use senin_display::{Configure, Region, Setting};
use senin_ui::Fonts;
use tiny_skia::{BlendMode, IntRect, Pixmap, PixmapPaint, Transform};

use crate::{view, App, Change};

#[derive(Default)]
pub(super) struct Frames {
    serial: Option<u32>,
    base: Option<Pixmap>,
    scratch: Option<Pixmap>,
    motion: Option<Motion>,
}

struct Motion {
    region: Region,
    current: Option<Pixmap>,
    started: Instant,
    effect: Effect,
}

enum Effect {
    Fade {
        previous: Pixmap,
        translate: bool,
    },
    Switch {
        setting: Setting,
        visual: view::Switch,
        start: f32,
        initial_velocity: f32,
        position: f32,
        velocity: f32,
    },
}

impl Motion {
    fn pixels(&self) -> &Pixmap {
        self.current.as_ref().unwrap()
    }

    fn draw(&mut self, base: &Pixmap, fonts: &Fonts, now: Instant) -> bool {
        let seconds = now.saturating_duration_since(self.started).as_secs_f32();
        // Same critically damped response as the desktop panels.
        let rate = 28.0;
        let phase = seconds * rate;
        let decay = (-phase).exp();
        let remaining = (1.0 + phase) * decay;
        let active = remaining > 0.005;
        if active {
            if let Effect::Switch {
                visual,
                start,
                initial_velocity,
                position,
                velocity,
                ..
            } = &mut self.effect
            {
                let distance = *start - visual.position;
                let coefficient = *initial_velocity + rate * distance;
                *position = visual.position + (distance + coefficient * seconds) * decay;
                *velocity = (*initial_velocity - rate * coefficient * seconds) * decay;
                let pixels = self.current.take().unwrap();
                self.current = Some(visual.paint(pixels, fonts, *position));
                return true;
            }
        }
        let current = self.current.as_mut().unwrap();
        draw_region(current, self.region, base);
        if let Effect::Fade {
            previous,
            translate,
        } = &self.effect
        {
            if !active {
                return false;
            }
            let paint = PixmapPaint {
                opacity: remaining,
                ..PixmapPaint::default()
            };
            let offset = if *translate {
                7.0 * (1.0 - remaining)
            } else {
                0.0
            };
            current.draw_pixmap(
                0,
                0,
                previous.as_ref(),
                &paint,
                Transform::from_translate(0.0, -offset),
                None,
            );
        }
        active
    }
}

impl Frames {
    pub fn animating(&self) -> bool {
        self.motion.is_some()
    }

    pub fn update(
        &mut self,
        stream: &mut impl Write,
        app: &App,
        fonts: &Fonts,
        config: Configure,
        change: Change,
        now: Instant,
    ) -> io::Result<()> {
        let layout = view::Layout::new(app, config);
        let pixels = self
            .scratch
            .take()
            .filter(|frame| (frame.width(), frame.height()) == (config.width, config.height))
            .or_else(|| Pixmap::new(config.width, config.height))
            .ok_or_else(|| io::Error::other("could not allocate Settings frame"))?;
        let next = view::paint(app, fonts, &layout, pixels);
        let Some(base) = self.base.replace(next) else {
            return self.present_full(stream, config);
        };
        if self.serial != Some(config.serial) {
            self.scratch = Some(base);
            return self.present_full(stream, config);
        }

        let next = self.base.as_ref().unwrap();
        let mut damage = difference(&base, next);
        let animated = match change {
            Change::Instant => None,
            Change::Page => Some(layout.pane_region()),
            Change::Menu => damage,
            Change::Setting(setting) => layout.setting_region(setting),
        }
        .filter(|region| !app.reduced_motion() && region.byte_len(config).is_some());

        if let Some(region) = animated.filter(|_| damage.is_some()) {
            let mut previous = base.clone_rect(rect(region)).unwrap();
            let prior = self.motion.take();
            if let Some(motion) = &prior {
                draw_motion(&mut previous, region, motion);
                damage = union(damage, motion.region);
            }
            let current = previous.clone();
            let effect = if let Change::Setting(setting) = change {
                layout
                    .switch(app, setting, region)
                    .filter(|_| !app.reduced_motion())
                    .map(|visual| {
                        let (start, initial_velocity) = match prior.map(|motion| motion.effect) {
                            Some(Effect::Switch {
                                setting: prior,
                                position,
                                velocity,
                                ..
                            }) if prior == setting => (position, velocity),
                            _ => (1.0 - visual.position, 0.0),
                        };
                        Effect::Switch {
                            setting,
                            visual,
                            start,
                            initial_velocity,
                            position: start,
                            velocity: initial_velocity,
                        }
                    })
            } else {
                None
            }
            .unwrap_or(Effect::Fade {
                previous,
                translate: matches!(change, Change::Page) && !app.reduced_motion(),
            });
            self.motion = Some(Motion {
                region,
                current: Some(current),
                started: now,
                effect,
            });
        } else if let Some(motion) = &self.motion {
            if damage.is_some_and(|update| rect(update).intersect(&rect(motion.region)).is_some()) {
                damage = union(damage, motion.region);
                self.motion = None;
            }
        }
        if let Some(region) = damage {
            let mut patch = next.clone_rect(rect(region)).unwrap();
            if let Some(motion) = &self.motion {
                draw_motion(&mut patch, region, motion);
            }
            senin_display::present_region(stream, config, region, patch.data())?;
        }
        self.scratch = Some(base);
        Ok(())
    }

    pub fn animate(
        &mut self,
        stream: &mut impl Write,
        config: Configure,
        fonts: &Fonts,
        now: Instant,
    ) -> io::Result<()> {
        let (Some(motion), Some(base)) = (&mut self.motion, &self.base) else {
            return Ok(());
        };
        let active = motion.draw(base, fonts, now);
        senin_display::present_region(stream, config, motion.region, motion.pixels().data())?;
        if !active {
            self.motion = None;
        }
        Ok(())
    }

    fn present_full(&mut self, stream: &mut impl Write, config: Configure) -> io::Result<()> {
        self.motion = None;
        self.serial = Some(config.serial);
        senin_display::present(stream, config, self.base.as_ref().unwrap().data())
    }
}

fn rect(region: Region) -> IntRect {
    IntRect::from_xywh(
        i32::from(region.x),
        i32::from(region.y),
        u32::from(region.width),
        u32::from(region.height),
    )
    .expect("nonempty frame region")
}

fn draw_region(destination: &mut Pixmap, region: Region, source: &Pixmap) {
    destination.draw_pixmap(
        -i32::from(region.x),
        -i32::from(region.y),
        source.as_ref(),
        &PixmapPaint {
            blend_mode: BlendMode::Source,
            ..PixmapPaint::default()
        },
        Transform::identity(),
        None,
    );
}

fn draw_motion(destination: &mut Pixmap, region: Region, motion: &Motion) {
    destination.draw_pixmap(
        i32::from(motion.region.x) - i32::from(region.x),
        i32::from(motion.region.y) - i32::from(region.y),
        motion.pixels().as_ref(),
        &PixmapPaint {
            blend_mode: BlendMode::Source,
            ..PixmapPaint::default()
        },
        Transform::identity(),
        None,
    );
}

fn difference(before: &Pixmap, after: &Pixmap) -> Option<Region> {
    let width = before.width() as usize;
    let (mut left, mut top, mut right, mut bottom) = (width, before.height() as usize, 0, 0);
    for (y, (old, new)) in before
        .pixels()
        .chunks_exact(width)
        .zip(after.pixels().chunks_exact(width))
        .enumerate()
    {
        if old == new {
            continue;
        }
        left = left.min(old.iter().zip(new).position(|(a, b)| a != b).unwrap());
        right = right.max(width - old.iter().zip(new).rev().position(|(a, b)| a != b).unwrap());
        top = top.min(y);
        bottom = y + 1;
    }
    (left < right).then(|| Region {
        x: left as u16,
        y: top as u16,
        width: (right - left) as u16,
        height: (bottom - top) as u16,
    })
}

fn union(first: Option<Region>, second: Region) -> Option<Region> {
    Some(if let Some(first) = first {
        let x = first.x.min(second.x);
        let y = first.y.min(second.y);
        Region {
            x,
            y,
            width: (first.x + first.width).max(second.x + second.width) - x,
            height: (first.y + first.height).max(second.y + second.height) - y,
        }
    } else {
        second
    })
}
