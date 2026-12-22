//! X11 clients and override-redirect popups live outside the Senin framebuffer.
//! Keep the X compositor scoped to this desktop and to the glass preference.
use std::process::{Child, Command, Stdio};

#[derive(Default)]
pub(super) struct ExternalGlass {
    child: Option<Child>,
    enabled: bool,
}

impl ExternalGlass {
    pub fn update(&mut self, enabled: bool) {
        if enabled != self.enabled {
            self.enabled = enabled;
            if enabled {
                self.start();
            } else {
                self.stop();
            }
        } else if let Some(child) = &mut self.child {
            if let Ok(Some(status)) = child.try_wait() {
                self.child = None;
                tracing::warn!(%status, "X11 glass compositor exited");
            }
        }
    }

    fn start(&mut self) {
        // Only opt managed applications and known popup types into translucency.
        // Leave the desktop, locker, and unclassified override-redirect windows alone.
        let mut command = Command::new("/usr/bin/picom");
        crate::session_child(&mut command);
        command.stdin(Stdio::null()).args([
            "--config", "/dev/null", "--blur-background", "--blur-background-fixed",
            "--opacity-rule", "90:class_g = 'SeninShell'",
            "--opacity-rule", "90:class_g = 'SeninDrag'",
            "--opacity-rule", "90:window_type *= 'menu' || window_type = 'tooltip' || window_type = 'combo' || window_type = 'notification'",
            "--opacity-rule", "92:!override_redirect && class_g && class_g != 'Senin' && \
             class_g != 'XSecureLock' && class_g != 'xsecurelock' && (window_type = 'normal' || \
             window_type = 'dialog' || window_type = 'utility' || window_type = 'splash')",
        ]);
        // GLX texture-from-pixmap can produce black EGL desktop frames.
        // XRender reads the composed pixmap on both software and EGL hosts.
        command.args([
            "--backend",
            "xrender",
            "--blur-method",
            "gaussian",
            "--blur-size",
            "24",
            "--blur-deviation",
            "14",
        ]);
        match command.spawn() {
            Ok(child) => self.child = Some(child),
            Err(error) => tracing::warn!(%error, "could not enable X11 blur"),
        }
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ExternalGlass {
    fn drop(&mut self) {
        self.stop();
    }
}
