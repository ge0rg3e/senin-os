use std::{
    process::Command,
    thread::{self, JoinHandle},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Power {
    Logout,
    SignOut,
    Suspend,
    Restart,
    Shutdown,
}

impl Power {
    pub const SYSTEM: [Self; 3] = [Self::Suspend, Self::Restart, Self::Shutdown];

    pub fn icon(self) -> &'static str {
        match self {
            Self::Logout => "lock",
            Self::SignOut => "signout",
            Self::Suspend => "moon",
            Self::Restart => "restart",
            Self::Shutdown => "power",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Logout => "Lock",
            Self::SignOut => "Sign out",
            Self::Suspend => "Suspend",
            Self::Restart => "Restart",
            Self::Shutdown => "Shut down",
        }
    }

    fn method(self) -> &'static str {
        match self {
            Self::Logout => unreachable!("logout is local"),
            Self::SignOut => unreachable!("sign out is a session action"),
            Self::Suspend => "Suspend",
            Self::Restart => "Reboot",
            Self::Shutdown => "PowerOff",
        }
    }
}

fn login_manager() -> Command {
    let mut command = Command::new("/usr/bin/busctl");
    command.args([
        "--system",
        "--timeout=5s",
        "--allow-interactive-authorization=no",
        "call",
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    ]);
    command
}

fn available(mut allowed: impl FnMut(&str) -> bool) -> Vec<Power> {
    let mut options = vec![Power::Logout, Power::SignOut];
    for action in Power::SYSTEM {
        if allowed(&format!("Can{}", action.method())) {
            options.push(action);
        }
    }
    options
}

pub(crate) struct PowerMenu {
    pub options: Vec<Power>,
    pub focus: Option<Power>,
    pub confirmation: Option<Power>,
    probe: Option<JoinHandle<Vec<Power>>>,
    request: Option<JoinHandle<Option<String>>>,
}

impl PowerMenu {
    pub const WIDTH: i32 = 175;
    pub const ROW: i32 = 34;

    pub fn paint<'a>(
        c: &mut senin_ui::Canvas<'_>,
        area: senin_ui::Area,
        rows: impl Iterator<Item = (&'a str, &'a str, bool, bool)>,
    ) {
        use senin_ui::{Area, HOVER, SIDE, TEXT};
        c.fill(area, 13., SIDE);
        c.outline_alpha(area, 13., 0xffffff, 38);
        let height = Self::ROW as f32;
        for (i, (label, icon, enabled, active)) in rows.enumerate() {
            let row = Area::new(6., 6. + i as f32 * height, area.w - 12., height);
            if active && enabled {
                c.fill(row, 8., HOVER);
            }
            let color = if enabled { TEXT } else { 0x848589 };
            c.icon(24., row.y + height / 2., 17., icon, color);
            c.text(
                Area::new(45., row.y, area.w - 54., height),
                label,
                13.,
                color,
                false,
                false,
            );
        }
    }

    pub fn new(session: bool) -> Self {
        Self {
            options: if session {
                vec![Power::Logout, Power::SignOut]
            } else {
                vec![Power::Logout]
            },
            focus: None,
            confirmation: None,
            probe: session.then(|| {
                thread::spawn(|| {
                    available(|method| {
                        login_manager().arg(method).output().is_ok_and(|out| {
                            out.status.success() && out.stdout.trim_ascii() == br#"s "yes""#
                        })
                    })
                })
            }),
            request: None,
        }
    }

    pub fn reset(&mut self) {
        self.focus = None;
        self.confirmation = None;
    }

    pub fn select(&mut self, action: Power) -> bool {
        if !self.options.contains(&action) || self.request.is_some() {
            return false;
        }
        self.focus = Some(action);
        self.confirmation = None;
        true
    }

    pub fn step(&mut self, forward: bool) {
        let index = self
            .options
            .iter()
            .position(|&a| Some(a) == self.focus)
            .unwrap_or(0);
        let len = self.options.len();
        self.focus = Some(self.options[(index + if forward { 1 } else { len - 1 }) % len]);
        self.confirmation = None;
    }

    pub fn run(&mut self, action: Power, sounds: super::sounds::Player) {
        self.request = Some(thread::spawn(move || {
            if action == Power::SignOut {
                let session = std::env::var("XDG_SESSION_ID").ok();
                let result = session.map(|session| {
                    Command::new("loginctl")
                        .args(["terminate-session", session.as_str()])
                        .status()
                });
                return match result {
                    Some(Ok(status)) if status.success() => None,
                    _ => Some(format!("{} request failed", action.label())),
                };
            }
            if matches!(action, Power::Restart | Power::Shutdown) {
                sounds.play_and_wait(super::sounds::Sound::Poweroff);
            }
            // Let logind enforce permissions and inhibitors. Never prompt for privileges.
            let result = login_manager()
                .args([action.method(), "b", "false"])
                .status();
            (!result.is_ok_and(|status| status.success()))
                .then(|| format!("{} request failed", action.label()))
        }));
    }

    pub fn poll(&mut self) -> (bool, Option<String>) {
        if self.probe.as_ref().is_some_and(JoinHandle::is_finished) {
            if let Ok(options) = self.probe.take().unwrap().join() {
                self.options = options;
            }
            return (true, None);
        }
        if self.request.as_ref().is_some_and(JoinHandle::is_finished) {
            let error = self
                .request
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Some("Power request failed".into()));
            return (true, error);
        }
        (false, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_only_allows_logout() {
        let mut menu = PowerMenu::new(false);
        assert_eq!(menu.options, [Power::Logout]);
        assert!(!menu.select(Power::Shutdown));
        assert!(menu.select(Power::Logout));
    }

    #[test]
    fn navigation_and_cancel_disarm_confirmation() {
        let mut menu = PowerMenu::new(false);
        menu.options = available(|name| matches!(name, "CanReboot" | "CanPowerOff"));
        assert_eq!(
            menu.options,
            [
                Power::Logout,
                Power::SignOut,
                Power::Restart,
                Power::Shutdown
            ]
        );
        assert!(menu.select(Power::Logout));
        menu.step(false);
        assert_eq!(menu.focus, Some(Power::Shutdown));
        assert_eq!(menu.confirmation, None);
        assert!(menu.select(Power::Shutdown));
        menu.reset();
        assert!(menu.select(Power::Restart));
    }
}
