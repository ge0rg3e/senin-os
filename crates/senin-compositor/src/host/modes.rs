use super::{randr, Desktop, Duration, Error, Instant, RustConnection, MAX_HEIGHT, MAX_WIDTH};
use senin_display::{DisplayAction as Action, DisplayStatus};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Mode {
    size: (u16, u16),
    rate: u16,
}

pub(super) fn logical((w, h): (u16, u16), scale: u8) -> (u16, u16) {
    let convert = |n| (u32::from(n) * 100).div_ceil(u32::from(scale)) as u16;
    (convert(w), convert(h))
}

fn supported_size(width: u16, height: u16) -> bool {
    // Keep the 640×480 fallback selectable so RandR can switch away and roll back.
    senin_display::scale_fits((width, height), 100)
        && u32::from(width) <= MAX_WIDTH
        && u32::from(height) <= MAX_HEIGHT
}

struct Screen {
    root: u32,
    output: u32,
    crtc: u32,
    timestamp: u32,
    current: Mode,
    modes: Vec<Mode>,
    ids: Vec<u32>,
}

impl Screen {
    fn read(conn: &RustConnection, root: u32) -> Result<Self, Error> {
        let resources = randr::get_screen_resources_current(conn, root)?.reply()?;
        let timestamp = resources.config_timestamp;
        let mut active = None;
        for output in resources.outputs {
            let info = randr::get_output_info(conn, output, timestamp)?.reply()?;
            if info.crtc != 0 && active.replace((output, info)).is_some() {
                return Err("multiple active outputs".into());
            }
        }
        let (output, info) = active.ok_or("no active output")?;
        let crtc = info.crtc;
        let state = randr::get_crtc_info(conn, crtc, timestamp)?.reply()?;
        if state.rotation != randr::Rotation::ROTATE0 || (state.x, state.y) != (0, 0) {
            return Err("unsupported display layout".into());
        }
        let mut modes = Vec::new();
        let mut ids = Vec::new();
        for m in resources.modes {
            if !info.modes.contains(&m.id) || !supported_size(m.width, m.height) {
                continue;
            }
            if let Some(rate) = super::mode_hz(&m) {
                modes.push(Mode {
                    size: (m.width, m.height),
                    rate: rate.round() as u16,
                });
                ids.push(m.id);
            }
        }
        let index = ids
            .iter()
            .position(|&id| id == state.mode)
            .ok_or("current mode unavailable")?;
        modes.swap(0, index);
        ids.swap(0, index);
        Ok(Self {
            root,
            output,
            crtc,
            timestamp,
            current: modes[0],
            modes,
            ids,
        })
    }

    fn set(&self, conn: &RustConnection, mode: Mode) -> Result<(), Error> {
        if self.current == mode {
            return Ok(());
        }
        let index = self
            .modes
            .iter()
            .position(|m| *m == mode)
            .ok_or("mode no longer available")?;
        let resize = |(w, h): (u16, u16)| -> Result<(), Error> {
            let mm = |pixels| u32::from(pixels) * 254 / 960;
            randr::set_screen_size(conn, self.root, w, h, mm(w), mm(h))?.check()?;
            Ok(())
        };
        let apply = |id| -> Result<(), Error> {
            let result = randr::set_crtc_config(
                conn,
                self.crtc,
                x11rb::CURRENT_TIME,
                self.timestamp,
                0,
                0,
                id,
                randr::Rotation::ROTATE0,
                &[self.output],
            )?
            .reply()?;
            if result.status != randr::SetConfig::SUCCESS {
                return Err("mode rejected".into());
            }
            Ok(())
        };
        // Both modes need to fit until the output switches. Never disable the only CRTC.
        let old = self.current.size;
        let new = mode.size;
        let envelope = (old.0.max(new.0), old.1.max(new.1));
        if envelope != old {
            resize(envelope)?;
        }
        if let Err(error) = apply(self.ids[index]) {
            if envelope != old {
                resize(old)?;
            }
            return Err(error);
        }
        if envelope != new {
            if let Err(error) = resize(new) {
                apply(self.ids[0])?;
                if envelope != old {
                    resize(old)?;
                }
                return Err(error);
            }
        }
        Ok(())
    }
}

fn next(modes: &[Mode], current: Mode, action: Action) -> Option<Mode> {
    let mut choices = Vec::new();
    for &mode in modes {
        match action {
            Action::Smaller | Action::Larger => {
                if !choices.iter().any(|m: &Mode| m.size == mode.size) {
                    choices.push(
                        *modes
                            .iter()
                            .filter(|m| m.size == mode.size)
                            .min_by_key(|m| m.rate.abs_diff(current.rate))?,
                    );
                }
            }
            Action::Slower | Action::Faster if mode.size == current.size => choices.push(mode),
            _ => {}
        }
    }
    choices.sort_by_key(|m| (m.size, m.rate));
    choices.dedup();
    if choices.len() < 2 {
        return None;
    }
    let i = choices.iter().position(|m| *m == current)?;
    let delta = if matches!(action, Action::Smaller | Action::Slower) {
        choices.len() - 1
    } else {
        1
    };
    Some(choices[(i + delta) % choices.len()])
}

#[derive(Default)]
pub(super) struct Modes {
    initialized: bool,
    pending: Option<((Mode, u8), Instant)>,
    status: DisplayStatus,
}

impl Modes {
    pub(super) fn poll(
        &mut self,
        conn: &RustConnection,
        root: u32,
        desktop: &mut Desktop,
        changed: bool,
    ) -> bool {
        let now = Instant::now();
        let mut request = desktop.display_request.take();
        if self.pending.is_some_and(|(_, deadline)| now >= deadline) {
            request = Some(Action::Revert);
        }
        let refresh = changed || !self.initialized || request.is_some();
        if refresh {
            match Screen::read(conn, root) {
                Ok(mut screen) => {
                    if !self.initialized && request.is_none() {
                        if let Some((w, h, rate, scale)) = desktop
                            .input_shell()
                            .and_then(|shell| shell.saved_display())
                        {
                            let saved = Mode { size: (w, h), rate };
                            if screen.modes.contains(&saved) {
                                match screen.set(conn, saved) {
                                    Ok(()) => {
                                        screen.current = saved;
                                        self.status.scale = scale;
                                    }
                                    Err(error) => {
                                        tracing::warn!(%error, "could not restore saved display mode")
                                    }
                                }
                            }
                        }
                    }
                    desktop.physical_size = Some(screen.current.size);
                    // Publish the available physical modes alongside the session socket.
                    // Always validate a selection against RandR again before applying it.
                    let path = desktop.socket.with_extension("modes");
                    let tmp = path.with_extension("modes.tmp");
                    let list: String = screen
                        .modes
                        .iter()
                        .map(|m| format!("{} {} {}\n", m.size.0, m.size.1, m.rate))
                        .collect();
                    if std::fs::write(&tmp, list).is_ok() {
                        let _ = std::fs::rename(tmp, path);
                    }
                    let scale = self.status.scale.max(100);
                    self.status.scale = if senin_display::scale_fits(screen.current.size, scale) {
                        scale
                    } else {
                        100
                    };
                    self.status.resolution =
                        next(&screen.modes, screen.current, Action::Larger).is_some();
                    self.status.refresh =
                        next(&screen.modes, screen.current, Action::Faster).is_some();
                    if let Some(action) = request {
                        self.status.failed = false;
                        let target = match (self.pending, action) {
                            (Some(_), Action::Keep) => {
                                if let Some(shell) = desktop.input_shell() {
                                    shell.save_display(
                                        screen.current.size,
                                        screen.current.rate,
                                        self.status.scale,
                                    );
                                }
                                self.pending = None;
                                None
                            }
                            (Some((previous, _)), Action::Revert) => Some(previous),
                            (None, Action::ScaleUp | Action::ScaleDown) => {
                                let scale = if action == Action::ScaleUp {
                                    self.status.scale + 25
                                } else {
                                    self.status.scale - 25
                                };
                                senin_display::scale_fits(screen.current.size, scale)
                                    .then_some((screen.current, scale))
                            }
                            (
                                None,
                                Action::Select {
                                    width,
                                    height,
                                    rate,
                                    scale,
                                },
                            ) => {
                                let mode = Mode {
                                    size: (width, height),
                                    rate,
                                };
                                (screen.modes.contains(&mode)
                                    && senin_display::scale_fits(mode.size, scale)
                                    && (mode, scale) != (screen.current, self.status.scale))
                                    .then_some((mode, scale))
                            }
                            (None, action) => {
                                next(&screen.modes, screen.current, action).map(|mode| {
                                    let mut scale = self.status.scale;
                                    while scale > 100
                                        && !senin_display::scale_fits(mode.size, scale)
                                    {
                                        scale -= 25;
                                    }
                                    (mode, scale)
                                })
                            }
                            _ => None,
                        };
                        if let Some(target) = target {
                            let restoring = self.pending.take().is_some();
                            if let Err(error) = screen.set(conn, target.0) {
                                tracing::warn!(%error,"display change failed");
                                self.status.failed = true;
                            } else {
                                let previous = self.status.scale;
                                self.status.scale = target.1;
                                if !restoring {
                                    self.pending = Some((
                                        (screen.current, previous),
                                        now + Duration::from_secs(15),
                                    ));
                                }
                            }
                        }
                    }
                }
                Err(error) => {
                    desktop.physical_size = None;
                    tracing::debug!(%error,"display controls unavailable");
                    // Preserve rollback across transient queries during a mode switch.
                    if request == Some(Action::Revert) {
                        self.pending = None;
                    }
                    self.status = DisplayStatus {
                        failed: self.pending.is_some() || request.is_some(),
                        ..Default::default()
                    };
                }
            }
        }
        self.initialized = true;
        self.status.seconds = self.pending.map_or(0, |(_, until)| {
            until.saturating_duration_since(now).as_secs_f32().ceil() as u8
        });
        desktop.display_status = self.status;
        refresh
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fallback_resolution_can_switch_to_a_larger_mode() {
        let modes: Vec<_> = [(320, 240), (640, 480), (1280, 800)]
            .into_iter()
            .filter(|&(w, h)| supported_size(w, h))
            .map(|size| Mode { size, rate: 60 })
            .collect();
        assert_eq!(modes.len(), 2);
        assert_eq!(modes[0].size, (640, 480));
        assert_eq!(next(&modes, modes[0], Action::Larger), Some(modes[1]));
    }

    #[test]
    fn scale_preserves_physical_mode_and_rounds_outward() {
        assert_eq!(logical((1280, 800), 125), (1024, 640));
        assert_eq!(logical((1280, 800), 150), (854, 534));
        assert!(senin_display::scale_fits((800, 600), 125));
        assert!(!senin_display::scale_fits((800, 600), 150));
    }
    #[test]
    fn resolution_prefers_nearest_rate_and_wraps() {
        let a = Mode {
            size: (1024, 768),
            rate: 60,
        };
        let b = Mode {
            size: (1280, 800),
            rate: 60,
        };
        let c = Mode { rate: 75, ..b };
        let modes = [a, c, b];
        assert_eq!(next(&modes, a, Action::Larger), Some(b));
        assert_eq!(next(&modes, c, Action::Larger), Some(a));
        assert_eq!(next(&modes, a, Action::Faster), None);
        assert_eq!(next(&modes, b, Action::Faster), Some(c));
        assert_eq!(next(&modes, b, Action::Slower), Some(c));
    }
}
