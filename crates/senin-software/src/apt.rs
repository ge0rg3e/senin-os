use crate::{catalog::valid_id, drivers::Driver};
use std::{io, process::Command};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    Refresh,
    UpdateDesktop,
    RollbackDesktop,
    Install(String),
    Driver(Driver),
    Upgrade(Vec<String>),
    Remove(String),
    Uninstall(crate::removal::Removal),
}
impl Task {
    pub fn is_desktop(&self) -> bool {
        matches!(self, Self::UpdateDesktop | Self::RollbackDesktop)
    }
    pub fn title(&self) -> String {
        match self {
            Self::Refresh => "Refresh package lists?".into(),
            Self::UpdateDesktop => "Install the latest Senin desktop?".into(),
            Self::RollbackDesktop => "Restore the previous Senin desktop?".into(),
            Self::Driver(driver) => format!("Install {}?", driver.name()),
            Self::Install(id) if id == "obs-studio" => "Install OBS Studio and obs-plugins?".into(),
            Self::Install(id) => format!("Install {id}?"),
            Self::Upgrade(ids) if ids.len() == 1 => format!("Update {}?", ids[0]),
            Self::Upgrade(ids) => format!("Update {} packages?", ids.len()),
            Self::Uninstall(target) => format!("Uninstall {}?", target.id()),
            Self::Remove(id) => format!("Remove {id}?"),
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Refresh => "Refresh",
            Self::UpdateDesktop => "Update",
            Self::RollbackDesktop => "Roll back",
            Self::Install(_) | Self::Driver(_) => "Install",
            Self::Upgrade(_) => "Update",
            Self::Remove(_) => "Remove",
            Self::Uninstall(_) => "Uninstall",
        }
    }
    fn ids(&self) -> &[String] {
        match self {
            Self::Uninstall(_)
            | Self::Refresh
            | Self::UpdateDesktop
            | Self::RollbackDesktop
            | Self::Driver(_) => &[],
            Self::Upgrade(ids) => ids,
            Self::Install(id) | Self::Remove(id) => std::slice::from_ref(id),
        }
    }
    fn parse(args: &[String]) -> io::Result<Self> {
        let invalid = || io::Error::other("Invalid package operation");
        let (op, ids) = args.split_first().ok_or_else(invalid)?;
        if !ids.iter().all(|id| valid_id(id)) {
            return Err(invalid());
        }
        match (op.as_str(), ids) {
            ("Driver", [id]) => Driver::parse(id).map(Self::Driver).ok_or_else(invalid),
            ("Install", [id]) => Ok(Self::Install(id.clone())),
            ("Update", [_, ..]) => Ok(Self::Upgrade(ids.to_vec())),
            ("Remove", [id]) => Ok(Self::Remove(id.clone())),
            _ => Err(invalid()),
        }
    }
    // Debian ships the Wayland capture source as a recommendation. Keep
    // --no-install-recommends for unrelated packages (including VLC).
    fn apt_ids(&self) -> impl Iterator<Item = &str> {
        let capture = matches!(self, Self::Install(id) if id == "obs-studio");
        self.ids()
            .iter()
            .map(String::as_str)
            .chain(capture.then_some("obs-plugins"))
    }

    fn options(&self) -> &'static [&'static str] {
        match self {
            Self::Refresh
            | Self::UpdateDesktop
            | Self::RollbackDesktop
            | Self::Driver(_)
            | Self::Uninstall(_) => {
                unreachable!("Not an APT operation")
            }
            Self::Install(_) => &["--no-install-recommends", "--no-remove", "install"],
            Self::Upgrade(_) => &["--only-upgrade", "--no-remove", "install"],
            Self::Remove(_) => &["remove"],
        }
    }
    pub fn execute(&self) -> io::Result<()> {
        if let Self::Uninstall(target) = self {
            return target.execute();
        }
        if matches!(self, Self::Refresh) {
            let status = Command::new("/usr/bin/systemctl")
                .args(["--no-ask-password", "start", "senin-refresh.service"])
                .status()?;
            return if status.success() {
                Ok(())
            } else {
                Err(io::Error::other(
                    "Could not refresh lists. Check your connection or try again later.",
                ))
            };
        }
        let executable = std::env::current_exe()?;
        let mut terminal = Command::new(executable.with_file_name("senin-terminal"));
        terminal.arg("--exec").arg(executable);
        if let Self::Driver(driver) = self {
            terminal.args(["--apt", "Driver", driver.id()]);
        } else {
            terminal
                .arg(if self.is_desktop() {
                    "--desktop"
                } else {
                    "--apt"
                })
                .arg(self.label())
                .args(self.ids());
        }
        let exit = terminal.status()?;
        if !exit.success() {
            return Err(io::Error::other("Terminal closed unexpectedly"));
        }
        Ok(())
    }
    fn run(&self) -> io::Result<()> {
        if let Self::Driver(driver) = self {
            return driver.install();
        }
        if self.is_desktop() {
            let action = if self == &Self::UpdateDesktop {
                "install"
            } else {
                "rollback"
            };
            let exit = Command::new("/usr/bin/sudo")
                .args(["--", "/usr/local/bin/senin-update", action])
                .status()?;
            return if exit.success() {
                Ok(())
            } else {
                Err(io::Error::other(
                    "Desktop change failed. Check the messages above.",
                ))
            };
        }
        if let Self::Remove(id) = self {
            if crate::removal::protected(id) {
                return Err(io::Error::other("This system package cannot be removed."));
            }
            let plan = Command::new("/usr/bin/apt-get")
                .env("LC_ALL", "C")
                .args(["-s", "remove", id])
                .output()?;
            let text = String::from_utf8_lossy(&plan.stdout);
            if !plan.status.success() || !single_removal(&text, id) {
                eprintln!("{text}");
                return Err(io::Error::other(
                    "Cannot safely remove this application on its own.",
                ));
            }
        }
        let exit = Command::new("/usr/bin/sudo")
            .args(["--", "/usr/bin/apt-get"])
            .args(self.options())
            .args(self.apt_ids())
            .status()?;
        if !exit.success() {
            return Err(io::Error::other(
                "APT did not complete. Check the messages above.",
            ));
        }
        Ok(())
    }
}
fn single_removal(plan: &str, id: &str) -> bool {
    let mut removals = plan
        .lines()
        .filter_map(|line| line.strip_prefix("Remv "))
        .filter_map(|s| s.split_whitespace().next());
    removals.next() == Some(id) && removals.next().is_none()
}
/// Run as the session user on Terminal's PTY. Only sudo reads credentials.
pub fn interactive(args: &[String], caller: &str) -> io::Result<()> {
    let task = match args {
        [op, label] if op == "--desktop" && label == "Update" => Task::UpdateDesktop,
        [op, label] if op == "--desktop" && label == "Roll back" => Task::RollbackDesktop,
        [op, args @ ..] if op == "--apt" => Task::parse(args)?,
        _ => return Err(io::Error::other("Unknown software action")),
    };
    println!("{caller} · {} {}", task.label(), task.ids().join(" "));
    if let Err(e) = task.run() {
        eprintln!("{e}");
    } else {
        println!("Operation completed.");
    }
    println!("Press Enter to return to {caller}.");
    io::stdin().read_line(&mut String::new())?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn obs_installs_the_pipewire_plugin_only_on_install() {
        let install = Task::Install("obs-studio".into());
        assert_eq!(
            install.apt_ids().collect::<Vec<_>>(),
            ["obs-studio", "obs-plugins"]
        );
        assert_eq!(
            Task::Remove("obs-studio".into())
                .apt_ids()
                .collect::<Vec<_>>(),
            ["obs-studio"]
        );
        assert_eq!(
            Task::Install("other".into()).apt_ids().collect::<Vec<_>>(),
            ["other"]
        );
    }
    #[test]
    fn driver_command_accepts_only_known_profiles() {
        for driver in [Driver::Nvidia, Driver::Intel, Driver::Amd, Driver::Detector] {
            let task = Task::parse(&["Driver".into(), driver.id().into()]).unwrap();
            assert_eq!(task, Task::Driver(driver));
        }
        assert!(Task::parse(&["Driver".into(), "bash".into()]).is_err());
        assert!(Task::parse(&["Driver".into(), "nvidia".into(), "bash".into()]).is_err());
    }

    #[test]
    fn rejects_options_paths_and_apt_expressions() {
        for id in [
            "--allow-unauthenticated",
            "../file.deb",
            "vim-",
            "a*",
            "a/b",
            "a=1",
            "apt;id",
            "a b",
            "a:amd64",
        ] {
            assert!(Task::parse(&["Install".into(), id.into()]).is_err());
        }
        assert!(Task::parse(&["Install".into(), "galculator".into()]).is_ok());
        assert!(!single_removal(
            "Remv galculator [1]\nRemv desktop [1]",
            "galculator"
        ));
        assert!(single_removal("Remv galculator [1]", "galculator"));
    }
}
