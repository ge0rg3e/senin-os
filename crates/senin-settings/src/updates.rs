use senin_software::{
    apt::Task,
    catalog::{self, Package},
    desktop::{Desktop, Status},
    drivers::{self, Card},
};
use std::{
    io,
    thread::{self, JoinHandle},
};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Group {
    #[default]
    Overview,
    Desktop,
    System,
    Drivers,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Self::Overview => "Updates",
            Self::Desktop => "Senin Desktop",
            Self::System => "Operating system",
            Self::Drivers => "Drivers",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Open(Group),
    Refresh,
    CheckDesktop,
    Rescan,
    InstallDesktop,
    Rollback,
    Upgrade(Option<usize>),
    Driver(usize),
    Confirm,
    Cancel,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open(Group::Overview) => "Back",
            Self::Open(group) => group.title(),
            Self::Refresh => "Check for updates",
            Self::CheckDesktop => "Check",
            Self::Rescan => "Rescan",
            Self::InstallDesktop | Self::Upgrade(Some(_)) => "Update",
            Self::Rollback => "Roll back",
            Self::Upgrade(None) => "Update all",
            Self::Driver(_) => "Install",
            Self::Confirm => "Confirm",
            Self::Cancel => "Cancel",
        }
    }
}

#[derive(Default)]
pub struct Updates {
    pub group: Group,
    pub scroll: usize,
    pub desktop: Desktop,
    pub system: Vec<Package>,
    pub driver_packages: Vec<Package>,
    pub cards: Vec<Card>,
    pub confirm: Option<Task>,
    pub error: Option<String>,
    pub package_error: bool,
    pub scan_error: bool,
    desktop_check: Option<JoinHandle<Desktop>>,
    packages: Option<JoinHandle<io::Result<Vec<Package>>>>,
    scan: Option<JoinHandle<io::Result<Vec<Card>>>>,
    operation: Option<(Task, JoinHandle<io::Result<()>>)>,
}

fn finished<T>(job: &mut Option<JoinHandle<T>>) -> Option<thread::Result<T>> {
    if job.as_ref()?.is_finished() {
        Some(job.take()?.join())
    } else {
        None
    }
}

impl Updates {
    pub fn open(&mut self, group: Group) {
        self.group = group;
        self.scroll = 0;
        self.confirm = None;
    }

    pub fn load(&mut self) {
        if self.busy() {
            return;
        }
        self.check_desktop();
        self.reload_packages();
    }

    fn check_desktop(&mut self) {
        if self.desktop.can_check() {
            self.desktop.status = Status::Checking;
            self.desktop_check = Some(thread::spawn(Desktop::check));
        }
    }

    fn reload_packages(&mut self) {
        self.packages = Some(thread::spawn(catalog::system_updates));
        self.scan = Some(thread::spawn(drivers::scan));
    }

    pub fn busy(&self) -> bool {
        self.scanning()
            || self.loading()
            || self.desktop_check.is_some()
            || self.operation.is_some()
    }

    pub fn loading(&self) -> bool {
        self.packages.is_some()
    }

    pub fn scanning(&self) -> bool {
        self.scan.is_some()
    }

    pub fn running(&self) -> Option<&Task> {
        self.operation.as_ref().map(|(task, _)| task)
    }

    pub fn listed(&self) -> &[Package] {
        match self.group {
            Group::System => &self.system,
            Group::Drivers => &self.driver_packages,
            _ => &[],
        }
    }

    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some(result) = finished(&mut self.desktop_check) {
            self.desktop = result.unwrap_or_else(|_| Desktop {
                status: Status::Failed,
                ..Desktop::default()
            });
            changed = true;
        }
        if let Some(result) = finished(&mut self.packages) {
            self.package_error = !matches!(result, Ok(Ok(_)));
            let packages = result.ok().and_then(Result::ok).unwrap_or_default();
            (self.driver_packages, self.system) = packages.into_iter().partition(|p| p.driver());
            changed = true;
        }
        if let Some(result) = finished(&mut self.scan) {
            self.scan_error = !matches!(result, Ok(Ok(_)));
            self.cards = result.ok().and_then(Result::ok).unwrap_or_default();
            changed = true;
        }
        if self
            .operation
            .as_ref()
            .is_some_and(|(_, job)| job.is_finished())
        {
            let (task, job) = self.operation.take().unwrap();
            self.error = match job.join() {
                Ok(Ok(())) => None,
                Ok(Err(error)) => Some(error.to_string()),
                Err(_) => Some("Could not complete the update.".into()),
            };
            // Closing Terminal can mean cancellation. Read the actual installed state.
            if task.is_desktop() {
                self.desktop.finish(senin_update::current());
                self.check_desktop();
            } else {
                self.reload_packages();
            }
            changed = true;
        }
        changed
    }

    fn run(&mut self, task: Task) {
        self.error = None;
        if task.is_desktop() {
            self.desktop.status = Status::Applying;
        }
        let work = task.clone();
        self.operation = Some((task, thread::spawn(move || work.execute())));
    }

    pub fn activate(&mut self, action: Action) {
        if let Action::Open(group) = action {
            self.open(group);
            return;
        }
        if action == Action::Cancel {
            self.confirm = None;
            return;
        }
        if self.operation.is_some() {
            return;
        }
        if action == Action::Confirm {
            if let Some(task) = self.confirm.take() {
                self.run(task);
            }
            return;
        }
        if self.confirm.is_some() {
            return;
        }
        match action {
            Action::Refresh if !self.busy() => {
                self.check_desktop();
                self.run(Task::Refresh);
            }
            Action::CheckDesktop => self.check_desktop(),
            Action::Rescan if !self.scanning() => {
                self.scan = Some(thread::spawn(drivers::scan));
            }
            Action::InstallDesktop
                if self.group == Group::Desktop
                    && matches!(self.desktop.status, Status::Available(_)) =>
            {
                self.confirm = Some(Task::UpdateDesktop);
            }
            Action::Rollback
                if self.group == Group::Desktop
                    && self.desktop.can_check()
                    && self.desktop.previous.is_some() =>
            {
                self.confirm = Some(Task::RollbackDesktop);
            }
            Action::Upgrade(index) if !self.loading() => {
                let packages = self.listed();
                let chosen = match index {
                    Some(i) => packages.get(i..=i).unwrap_or_default(),
                    None => packages,
                };
                let ids: Vec<_> = chosen.iter().map(|p| p.id.clone()).collect();
                if !ids.is_empty() {
                    self.confirm = Some(Task::Upgrade(ids));
                }
            }
            Action::Driver(index) if self.group == Group::Drivers && !self.scanning() => {
                self.confirm = self
                    .cards
                    .get(index)
                    .and_then(|c| c.install)
                    .map(Task::Driver);
            }
            _ => {}
        }
    }

    pub fn description(&self, action: Action) -> String {
        match action {
            Action::Open(Group::Desktop) => {
                Some(format!("Senin Desktop. {}", self.desktop.description()))
            }
            Action::Open(Group::System) => {
                Some(format!("Operating system. {} updates", self.system.len()))
            }
            Action::Open(Group::Drivers) => {
                Some(format!("Drivers. {} graphics adapters", self.cards.len()))
            }
            Action::Upgrade(Some(i)) => self
                .listed()
                .get(i)
                .map(|p| format!("Update {} to {}", p.id, p.version)),
            Action::Driver(i) => self
                .cards
                .get(i)
                .map(|c| format!("{}. {}", c.name, c.status)),
            Action::Confirm | Action::Cancel => self
                .confirm
                .as_ref()
                .map(|task| format!("{} {}", task.title(), action.label())),
            _ => None,
        }
        .unwrap_or_else(|| action.label().into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use senin_software::{catalog::Icon, drivers::Driver};

    fn package(id: &str) -> Package {
        Package {
            id: id.into(),
            name: id.into(),
            description: String::new(),
            category: 7,
            size: 1024,
            version: "2".into(),
            installed: Some("1".into()),
            pending: true,
            desktop: false,
            icon: Icon::Png(&[]),
            shots: &[],
        }
    }

    #[test]
    fn package_actions_stay_in_the_selected_group() {
        let mut u = Updates {
            system: vec![package("linux-image-amd64"), package("libc6")],
            driver_packages: vec![package("firmware-amd-graphics")],
            ..Default::default()
        };
        u.open(Group::System);
        u.activate(Action::Upgrade(None));
        assert_eq!(
            u.confirm,
            Some(Task::Upgrade(vec![
                "linux-image-amd64".into(),
                "libc6".into()
            ]))
        );
        u.activate(Action::Cancel);
        u.activate(Action::Upgrade(Some(1)));
        assert_eq!(u.confirm, Some(Task::Upgrade(vec!["libc6".into()])));
        u.open(Group::Drivers);
        assert!(u.confirm.is_none());
        u.activate(Action::Upgrade(Some(1)));
        assert!(u.confirm.is_none());
        u.activate(Action::Upgrade(Some(0)));
        assert_eq!(
            u.confirm,
            Some(Task::Upgrade(vec!["firmware-amd-graphics".into()]))
        );
        assert!(!u.busy());
    }

    #[test]
    fn desktop_checks_and_rollback_are_independent_of_apt() {
        let mut u = Updates {
            package_error: true,
            ..Default::default()
        };
        u.open(Group::Desktop);
        u.desktop.version = Some("1.0.0".into());
        u.desktop.status = Status::MissingKey;
        u.activate(Action::InstallDesktop);
        u.activate(Action::Rollback);
        assert!(u.confirm.is_none());
        u.desktop.status = Status::Available("1.1.0".into());
        u.activate(Action::InstallDesktop);
        assert_eq!(u.confirm, Some(Task::UpdateDesktop));
        u.activate(Action::Cancel);
        u.desktop.finish(Some("1.0.0".into()));
        assert_eq!(u.desktop.status, Status::Idle);
        u.desktop.previous = Some("0.9.0".into());
        u.desktop.status = Status::Failed;
        u.activate(Action::Rollback);
        assert_eq!(u.confirm, Some(Task::RollbackDesktop));
        assert!(!u.busy());
        u.desktop.finish(Some("0.9.0".into()));
        assert_eq!(u.desktop.status, Status::SignOut);
    }

    #[test]
    fn only_recommended_drivers_offer_installation() {
        let mut u = Updates::default();
        u.open(Group::Drivers);
        u.cards.push(Card {
            name: "NVIDIA".into(),
            detail: String::new(),
            status: String::new(),
            install: None,
        });
        u.activate(Action::Driver(0));
        assert!(u.confirm.is_none());
        u.cards[0].install = Some(Driver::NvidiaVulkan);
        u.activate(Action::Driver(0));
        assert_eq!(u.confirm, Some(Task::Driver(Driver::NvidiaVulkan)));
        u.activate(Action::Cancel);
        assert!(u.confirm.is_none() && !u.busy());
    }
}
