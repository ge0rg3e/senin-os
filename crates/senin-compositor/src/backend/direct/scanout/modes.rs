//! Single-output DRM mode transactions. A pending flip must retire first.
use super::{BufferSlot, DrmFourcc, Error, Frame, Instant, Mode, Scanout, MAX_HEIGHT, MAX_WIDTH};
use crate::state::Desktop;
use drm::control::{Device, ModeFlags};
use senin_display::{DisplayAction as Action, DisplayStatus};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Choice {
    size: (u16, u16),
    rate: u16,
}

pub(super) fn hz(mode: Mode) -> u16 {
    let rate = mode.vrefresh();
    if rate > 0 {
        return rate.min(u16::MAX.into()) as u16;
    }
    let total = u64::from(mode.hsync().2) * u64::from(mode.vsync().2);
    ((u64::from(mode.clock()) * 1000 + total / 2) / total.max(1)).clamp(1, u16::MAX.into()) as u16
}

impl From<Mode> for Choice {
    fn from(mode: Mode) -> Self {
        Self {
            size: mode.size(),
            rate: hz(mode),
        }
    }
}

#[derive(Default)]
pub(crate) struct Modes {
    initialized: bool,
    choices: Vec<Choice>,
    pending: Option<(Mode, Instant)>,
    failed: bool,
}

impl Modes {
    fn target(&self, current: Choice, action: Action) -> Option<Choice> {
        match action {
            Action::Select {
                width,
                height,
                rate,
                scale: 100,
            } => {
                let mode = Choice {
                    size: (width, height),
                    rate,
                };
                self.choices.contains(&mode).then_some(mode)
            }
            Action::Smaller | Action::Larger | Action::Slower | Action::Faster => {
                let mut options = self.choices.clone();
                if matches!(action, Action::Smaller | Action::Larger) {
                    options.sort_by_key(|m| (m.size, m.rate.abs_diff(current.rate)));
                    options.dedup_by_key(|m| m.size);
                } else {
                    options.retain(|m| m.size == current.size);
                }
                let i = options.iter().position(|m| *m == current)?;
                let step = if matches!(action, Action::Smaller | Action::Slower) {
                    options.len() - 1
                } else {
                    1
                };
                Some(options[(i + step) % options.len()])
            }
            _ => None,
        }
    }

    pub(crate) fn poll(&mut self, output: &mut Scanout, desktop: &mut Desktop) -> bool {
        let now = Instant::now();
        let mut request = desktop.display_request.take();
        if self.pending.is_some_and(|(_, until)| now >= until) {
            request = Some(Action::Revert);
        }
        let mut changed = false;
        if !self.initialized || request.is_some() {
            let current = Choice::from(output.mode);
            let available = output.available();
            if let Ok(modes) = &available {
                self.choices = modes.iter().copied().map(Choice::from).collect();
                self.choices.sort_unstable();
                self.choices.dedup();
                let list: String = self
                    .choices
                    .iter()
                    .map(|m| format!("{} {} {}\n", m.size.0, m.size.1, m.rate))
                    .collect();
                let path = desktop.socket.with_extension("modes");
                let temp = path.with_extension("modes.tmp");
                if std::fs::write(&temp, list).is_ok() {
                    let _ = std::fs::rename(temp, path);
                }
            }
            let initial = !self.initialized && request.is_none();
            if initial && std::env::var_os("SENIN_SAFE_MODE").is_none() {
                if let Some((width, height, rate, _)) =
                    desktop.input_shell().and_then(|s| s.saved_display())
                {
                    request = Some(Action::Select {
                        width,
                        height,
                        rate,
                        scale: 100,
                    });
                }
            }
            self.initialized = true;
            let target = match (self.pending, request) {
                (Some(_), Some(Action::Keep)) => {
                    if let Some(shell) = desktop.input_shell() {
                        shell.save_display(current.size, current.rate, 100);
                    }
                    self.pending = None;
                    self.failed = false;
                    None
                }
                (Some((old, _)), Some(Action::Revert)) => {
                    self.pending = None;
                    Some(old)
                }
                (None, Some(action)) => {
                    let choice = self.target(current, action);
                    let target = available.ok().and_then(|modes| {
                        modes.into_iter().find(|m| Some(Choice::from(*m)) == choice)
                    });
                    self.failed = !initial && target.is_none();
                    target
                }
                _ => None,
            };
            if let Some(target) = target.filter(|m| *m != output.mode) {
                let previous = output.mode;
                match output.set_mode(target) {
                    Ok(()) => {
                        self.failed = false;
                        changed = true;
                        if !initial && request != Some(Action::Revert) {
                            self.pending =
                                Some((previous, Instant::now() + Duration::from_secs(15)));
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%error, "DRM mode change failed");
                        self.failed = true;
                    }
                }
            }
            desktop.physical_size = Some(output.mode.size());
            desktop.display_status = DisplayStatus {
                resolution: self.choices.iter().any(|m| m.size != output.mode.size()),
                refresh: self
                    .choices
                    .iter()
                    .any(|m| m.size == output.mode.size() && m.rate != output.refresh_hz()),
                scale: 100,
                seconds: 0,
                failed: self.failed,
            };
        }
        desktop.display_status.seconds = self.pending.map_or(0, |(_, until)| {
            until
                .saturating_duration_since(Instant::now())
                .as_secs_f32()
                .ceil() as u8
        });
        changed
    }
}

impl Scanout {
    fn available(&self) -> Result<Vec<Mode>, Error> {
        let info = self.card.get_connector(self.connector, false)?;
        Ok(info
            .modes()
            .iter()
            .copied()
            .filter(|mode| {
                let (w, h) = mode.size();
                u32::from(w) <= MAX_WIDTH
                    && u32::from(h) <= MAX_HEIGHT
                    && senin_display::scale_fits((w, h), 100)
                    && !mode.flags().contains(ModeFlags::INTERLACE)
            })
            .collect())
    }

    fn set_mode(&mut self, mode: Mode) -> Result<(), Error> {
        let (w, h) = mode.size();
        #[cfg(feature = "gbm-backend")]
        let size: crate::geometry::Size = (i32::from(w), i32::from(h)).into();
        let pixels = self
            .card
            .create_dumb_buffer((w.into(), h.into()), DrmFourcc::Xrgb8888, 32)?;
        let framebuffer = match self.card.add_framebuffer(&pixels, 24, 32) {
            Ok(id) => id,
            Err(error) => {
                let _ = self.card.destroy_dumb_buffer(pixels);
                return Err(error.into());
            }
        };
        let mut commit = || -> Result<(), Error> {
            self.card.set_crtc(
                self.previous.handle(),
                Some(framebuffer),
                (0, 0),
                &[self.connector],
                Some(mode),
            )?;
            // The new CRTC now owns a temporary black framebuffer. NVIDIA
            // requires releasing the old BO before destroying its EGL surface.
            if let Some(old) = self.front.take() {
                #[cfg(feature = "gbm-backend")]
                if let Frame::Gpu(frame) = old {
                    let _ = self.card.destroy_framebuffer(frame.framebuffer);
                }
                #[cfg(not(feature = "gbm-backend"))]
                drop(old);
            }
            Ok(())
        };
        #[cfg(feature = "gbm-backend")]
        let result = match &mut self.gpu {
            Some(gpu) if size != (self.mode.size().0 as i32, self.mode.size().1 as i32).into() => {
                gpu.resize(size, commit)
            }
            _ => commit(),
        };
        #[cfg(not(feature = "gbm-backend"))]
        let result = commit();
        if let Err(error) = result {
            let _ = self.card.destroy_framebuffer(framebuffer);
            let _ = self.card.destroy_dumb_buffer(pixels);
            return Err(error);
        }
        self.mode = mode;
        for slot in self.buffers.drain(..) {
            let _ = self.card.destroy_framebuffer(slot.framebuffer);
            let _ = self.card.destroy_dumb_buffer(slot.pixels);
        }
        self.buffers.push(BufferSlot {
            pixels,
            framebuffer,
        });
        self.front = Some(Frame::Cpu(0));
        Ok(())
    }
}
