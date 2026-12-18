use std::{
    ffi::{OsStr, OsString},
    io::{self, Read},
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

pub enum Pick<'a> {
    File,
    Media,
    Save(&'a OsStr),
}

#[derive(Debug, PartialEq)]
pub struct Selection {
    pub path: PathBuf,
    pub replace: bool,
}

/// A single-selection Files window owned by the requesting app.
pub struct FilePicker(Child);

impl FilePicker {
    pub const POLL: Duration = Duration::from_millis(40);

    pub fn launch(mode: Pick<'_>, directory: &Path) -> io::Result<Self> {
        let mut files = Command::new(std::env::current_exe()?.with_file_name("senin-files"));
        files.env_remove("SENIN_PICK_FILTERS");
        match mode {
            Pick::File => files.arg("--pick-file"),
            Pick::Media => files.arg("--pick-media"),
            Pick::Save(name) => files.arg("--save-document").arg(name),
        };
        if directory.is_dir() {
            files.arg(directory);
        }
        files
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .map(Self)
    }

    /// None while running, Ok(None) on cancellation. Files writes at most
    /// one Linux path and an optional confirmation byte before exiting.
    pub fn poll(&mut self) -> Option<io::Result<Option<Selection>>> {
        match self.0.try_wait() {
            Ok(None) => None,
            Err(error) => Some(Err(error)),
            Ok(Some(status)) if !status.success() => {
                Some(Err(io::Error::other("Files closed unexpectedly")))
            }
            Ok(Some(_)) => {
                let mut bytes = Vec::new();
                Some(
                    self.0
                        .stdout
                        .as_mut()?
                        .read_to_end(&mut bytes)
                        .and_then(|_| decode(bytes)),
                )
            }
        }
    }
}

impl Drop for FilePicker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn decode(mut bytes: Vec<u8>) -> io::Result<Option<Selection>> {
    if bytes.is_empty() {
        return Ok(None);
    }
    let replace = bytes.last() == Some(&0);
    if replace {
        bytes.pop();
    }
    if !bytes.starts_with(b"/") || bytes.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid selection from Files",
        ));
    }
    Ok(Some(Selection {
        path: OsString::from_vec(bytes).into(),
        replace,
    }))
}

#[test]
fn single_selection_preserves_path_bytes_and_requires_explicit_replace() {
    assert_eq!(decode(vec![]).unwrap(), None);
    assert!(decode(b"relative".to_vec()).is_err());
    assert!(decode(b"/a\0/b".to_vec()).is_err());
    let file = decode(b"/tmp/a \xff".to_vec()).unwrap().unwrap();
    assert_eq!(file.path.as_os_str().as_encoded_bytes(), b"/tmp/a \xff");
    assert!(!file.replace);
    assert!(decode(b"/tmp/a\0".to_vec()).unwrap().unwrap().replace);
}
