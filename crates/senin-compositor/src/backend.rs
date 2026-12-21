use std::time::Duration;

use rustix::event::{PollFd, PollFlags};

use crate::{
    geometry::{Rectangle, Size},
    host::Host,
    render::Canvas,
    state::{ClipboardRequest, Desktop},
    Error,
};

#[cfg(feature = "drm-backend")]
mod direct;

pub(crate) trait Backend {
    fn size(&self) -> Size;
    fn frame_interval(&self) -> Duration;
    fn refresh_hz(&self) -> u16;
    fn renderer_name(&self) -> &str;
    fn poll_fds<'a>(&'a self, sources: &mut Vec<PollFd<'a>>);
    fn poll(&mut self, desktop: &mut Desktop) -> Result<bool, Error>;
    fn paint(
        &mut self,
        desktop: &mut Desktop,
        canvas: &mut Canvas,
        damage: Option<Rectangle>,
    ) -> Result<(), Error>;
    fn update_clipboard(&mut self, desktop: &mut Desktop, requests: Vec<ClipboardRequest>);

    fn update_cursor(&mut self, desktop: &mut Desktop) -> Result<(), Error>;
    fn uses_egl(&self) -> bool {
        false
    }
    fn can_present(&self) -> bool {
        true
    }
    fn wait_timeout(&self) -> Duration {
        Duration::MAX
    }
    fn retain_login(&self, _: &Canvas) -> Result<(), Error> {
        Ok(())
    }
    fn focus_greeter(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

pub(crate) fn open(direct: bool, session: bool) -> Result<Box<dyn Backend>, Error> {
    if direct {
        #[cfg(feature = "drm-backend")]
        return Ok(Box::new(direct::Direct::new()?));
        #[cfg(not(feature = "drm-backend"))]
        return Err("the direct display backend requires the drm-backend Cargo feature".into());
    }
    Ok(Box::new(Host::new(session)?))
}

impl Backend for Host {
    fn size(&self) -> Size {
        self.size
    }
    fn frame_interval(&self) -> Duration {
        self.frame_interval
    }
    fn refresh_hz(&self) -> u16 {
        self.refresh_hz
    }
    fn renderer_name(&self) -> &str {
        self.renderer_name()
    }
    fn poll_fds<'a>(&'a self, sources: &mut Vec<PollFd<'a>>) {
        sources.push(PollFd::from_borrowed_fd(self.fd(), PollFlags::IN));
    }
    fn poll(&mut self, desktop: &mut Desktop) -> Result<bool, Error> {
        self.poll(desktop)
    }
    fn paint(
        &mut self,
        desktop: &mut Desktop,
        canvas: &mut Canvas,
        damage: Option<Rectangle>,
    ) -> Result<(), Error> {
        self.paint(desktop, canvas, damage)
    }
    fn update_clipboard(&mut self, desktop: &mut Desktop, requests: Vec<ClipboardRequest>) {
        self.update_clipboard(desktop, requests);
    }
    fn update_cursor(&mut self, desktop: &mut Desktop) -> Result<(), Error> {
        self.update_cursor(desktop)
    }
    fn uses_egl(&self) -> bool {
        self.uses_egl()
    }
    fn wait_timeout(&self) -> Duration {
        // X11 window geometry is monitored on a separate connection. There is
        // no pollable descriptor for its channel here, so wake the compositor
        // at the display cadence while compatibility windows are present.
        // Otherwise desktop cutouts can lag behind a moving external window
        // by the general idle timeout used by the main loop.
        if self.external_window_updates() {
            self.frame_interval
        } else {
            Duration::MAX
        }
    }
    fn retain_login(&self, frame: &Canvas) -> Result<(), Error> {
        self.retain_background(frame)
    }
    fn focus_greeter(&mut self) -> Result<(), Error> {
        self.focus_greeter()
    }
}
