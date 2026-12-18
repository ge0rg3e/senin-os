use crate::catalog::valid_id;
use std::{io, process::Command};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    Refresh,
    Install(String),
    Upgrade(Vec<String>),
    Remove(String),
}
impl Task {
    pub fn title(&self) -> String {
        match self {
            Self::Refresh => "Refresh package lists?".into(),
            Self::Install(id) => format!("Install {id}?"),
            Self::Upgrade(ids) if ids.len() == 1 => format!("Update {}?", ids[0]),
            Self::Upgrade(ids) => format!("Update {} packages?", ids.len()),
            Self::Remove(id) => format!("Remove {id}?"),
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Refresh => "Refresh",
            Self::Install(_) => "Install",
            Self::Upgrade(_) => "Update",
            Self::Remove(_) => "Remove",
        }
    }
    fn ids(&self) -> &[String] {
        match self {
            Self::Refresh => &[],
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
            ("Install", [id]) => Ok(Self::Install(id.clone())),
            ("Update", [_, ..]) => Ok(Self::Upgrade(ids.to_vec())),
            ("Remove", [id]) => Ok(Self::Remove(id.clone())),
            _ => Err(invalid()),
        }
    }
    fn options(&self) -> &'static [&'static str] {
        match self {
            Self::Refresh => unreachable!("Refresh uses the system service"),
            Self::Install(_) => &["--no-install-recommends", "--no-remove", "install"],
            Self::Upgrade(_) => &["--only-upgrade", "--no-remove", "install"],
            Self::Remove(_) => &["remove"],
        }
    }
    pub fn execute(&self) -> io::Result<()> {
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
        let software = std::env::current_exe()?;
        let exit = Command::new(software.with_file_name("senin-terminal"))
            .arg("--exec")
            .arg(software)
            .arg("--apt")
            .arg(self.label())
            .args(self.ids())
            .status()?;
        if !exit.success() {
            return Err(io::Error::other("Terminal closed unexpectedly"));
        }
        Ok(())
    }
    fn run(&self) -> io::Result<()> {
        if let Self::Remove(id) = self {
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
            .args(self.ids())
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
pub fn interactive(args: &[String]) -> io::Result<()> {
    let task = Task::parse(args)?;
    println!("Senin Software · {} {}", task.label(), task.ids().join(" "));
    if let Err(e) = task.run() {
        eprintln!("{e}");
    } else {
        println!("Operation completed.");
    }
    println!("Press Enter to return to Software.");
    io::stdin().read_line(&mut String::new())?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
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
