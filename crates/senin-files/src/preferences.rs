use std::{env, fs, io, path::PathBuf};

fn list_view_path() -> Option<PathBuf> {
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::home_dir().map(|home| home.join(".config")))?;
    Some(config.join("senin/files-list-view"))
}

pub fn list_view() -> bool {
    list_view_path().is_some_and(|path| path.is_file())
}

pub fn save_list_view(enabled: bool) -> io::Result<()> {
    let path = list_view_path().ok_or_else(|| io::Error::other("No configuration directory"))?;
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
