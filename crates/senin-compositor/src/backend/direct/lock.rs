//! Route the seat exclusively to an isolated password prompt while locked.
use super::{Backend, Canvas, Desktop, Direct, Duration, Error, Instant, Keyboard};
use rustix::event::{poll, Timespec};

fn elapsed(minutes: u8, idle: Duration) -> bool {
    minutes != 0 && idle >= Duration::from_secs(u64::from(minutes) * 60)
}

impl Direct {
    pub(super) fn check_lock(
        &mut self,
        desktop: &mut Desktop,
        release_input: &mut crate::backend::ReleaseInput<'_>,
    ) -> Result<(), Error> {
        let Some(shell) = desktop.input_shell().filter(|s| s.direct_lock) else {
            return Ok(());
        };
        if self.monitor.is_none() {
            self.monitor = super::logind::Monitor::start();
        }
        if self.monitor.as_ref().is_some_and(|m| m.requested()) {
            shell.lock();
        }
        let (lock, sleep) = shell.idle_minutes();
        let idle = self.last_input.elapsed();
        if !shell.lock_requested && !elapsed(lock, idle) && !elapsed(sleep, idle) {
            return Ok(());
        }
        shell.lock_requested = false;
        let mut suspend = std::mem::take(&mut shell.suspend_after_lock);
        let mut slept = false;
        desktop.share.stop(Default::default());
        desktop.stop_recording();
        desktop.pause_seat();
        release_input()?;
        desktop.speech_active(false);
        self.selection = None;
        self.pending_capture = None;
        self.resize_cursor = None;
        if let Some(active) = &mut self.active {
            active.keyboard = Keyboard::new()?;
        }
        // This desktop has no shell, clients, display socket or clipboard handlers.
        // Leave the user desktop parked until PAM reports success.
        let mut prompt = Desktop::new(desktop.socket.clone(), None, self.size)?;
        prompt.greeter = Some(crate::login::unlock::session_prompt()?);
        prompt.motion(self.point());
        let mut canvas = Canvas::new(self.size);
        let mut presented = false;
        let mut announced = false;
        loop {
            let drained = self.poll(&mut prompt, &mut || Ok(()))?;
            if !prompt.running {
                desktop.running = false;
                return Ok(());
            }
            let (changed, unlocked) = prompt.greeter.as_mut().unwrap().poll();
            if unlocked {
                // Sleep can leave the seat enabled throughout the lock screen.
                if let Some(active) = &mut self.active {
                    active.display.invalidate_after_resume();
                }
                break;
            }
            prompt.redraw |= changed;
            if self.can_present() {
                if presented && !announced {
                    if let Some(monitor) = &self.monitor {
                        monitor.presented(true);
                    }
                    announced = true;
                }
                if presented && !slept && (suspend || elapsed(sleep, self.last_input.elapsed())) {
                    if let Some(shell) = desktop.input_shell() {
                        shell.suspend_locked();
                    }
                    slept = true;
                    suspend = false;
                }
                if prompt.redraw {
                    self.paint(&mut prompt, &mut canvas, None)?;
                    presented = true;
                }
            }
            if drained {
                let mut fds = Vec::new();
                self.poll_fds(&mut fds);
                let timeout =
                    Timespec::try_from(self.wait_timeout().min(Duration::from_millis(50)))?;
                if let Err(error) = poll(&mut fds, Some(&timeout)) {
                    if error != rustix::io::Errno::INTR {
                        return Err(error.into());
                    }
                }
            }
        }
        if let Some(active) = &mut self.active {
            active.keyboard = Keyboard::new()?;
        }
        if let Some(monitor) = &self.monitor {
            monitor.requested();
            monitor.presented(false);
        }
        self.last_input = Instant::now();
        desktop.modifiers = Default::default();
        desktop.resize(self.size);
        desktop.share.output.reset(self.size);
        desktop.speech_active(true);
        desktop.motion(self.point());
        desktop.redraw = true;
        Ok(())
    }
}

#[test]
fn disabled_idle_timeout_never_locks() {
    assert!(!elapsed(0, Duration::MAX));
    assert!(!elapsed(1, Duration::from_secs(59)));
    assert!(elapsed(1, Duration::from_secs(60)));
}
