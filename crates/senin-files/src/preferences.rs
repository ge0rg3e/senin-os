use std::{env, fs, io, path::PathBuf};

// Independent flags let different Files windows change one preference
// without writing a stale copy of the other one.
#[derive(Clone, Copy)]
pub(super) enum Preference {
    ListView,
    ShowHidden,
}

impl Preference {
    fn path(self) -> Option<PathBuf> {
        let config = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| env::home_dir().map(|home| home.join(".config")))?;
        Some(config.join("senin").join(match self {
            Self::ListView => "files-list-view",
            Self::ShowHidden => "files-show-hidden",
        }))
    }

    pub fn enabled(self) -> bool {
        self.path().is_some_and(|path| path.is_file())
    }

    pub fn save(self, enabled: bool) -> io::Result<()> {
        let path = self
            .path()
            .ok_or_else(|| io::Error::other("No configuration directory"))?;
        if enabled {
            fs::create_dir_all(path.parent().unwrap())?;
            match fs::File::create_new(&path) {
                Ok(_) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && path.is_file() => Ok(()),
                Err(e) => Err(e),
            }
        } else {
            match fs::remove_file(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            }
        }
    }
}
