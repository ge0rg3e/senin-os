//! Desktop releases are signed together and are independent of the APT catalogue.
#[derive(Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Idle,
    Checking,
    Available(String),
    Current,
    Failed,
    MissingKey,
    Live,
    Unavailable,
    Applying,
    SignOut,
}

#[derive(Default)]
pub struct Desktop {
    pub version: Option<String>,
    pub previous: Option<String>,
    pub status: Status,
}

impl Desktop {
    pub fn check() -> Self {
        let version = senin_update::current();
        let live = senin_update::live_session();
        let status = if live {
            Status::Live
        } else if version.is_none() {
            Status::Unavailable
        } else if !senin_update::configured() {
            Status::MissingKey
        } else {
            match senin_update::check() {
                Ok(Some(next)) => Status::Available(next),
                Ok(None) => Status::Current,
                Err(error) => {
                    eprintln!("Desktop update check failed: {error}");
                    Status::Failed
                }
            }
        };
        Self {
            previous: if live || version.is_none() {
                None
            } else {
                senin_update::previous()
            },
            version,
            status,
        }
    }

    pub fn can_check(&self) -> bool {
        !matches!(
            self.status,
            Status::Checking | Status::Applying | Status::SignOut
        )
    }

    pub fn finish(&mut self, installed: Option<String>) {
        // The terminal can also close on cancellation or authentication failure.
        if installed.is_some() && self.version != installed {
            self.version = installed;
            self.status = Status::SignOut;
        } else {
            self.status = Status::Idle;
        }
    }

    pub fn description(&self) -> String {
        match &self.status {
            Status::Idle | Status::Checking => "Checking for updates…".into(),
            Status::Available(next) => format!("Version {next} available"),
            Status::Current => "Up to date".into(),
            Status::Failed => "Could not verify an update. Try again.".into(),
            Status::MissingKey => "Update signing key missing".into(),
            Status::Live => "Updates require an installed system".into(),
            Status::Unavailable => "Desktop updater unavailable".into(),
            Status::Applying => "Continue in Terminal".into(),
            Status::SignOut => "Sign out and back in to apply changes".into(),
        }
    }
}
