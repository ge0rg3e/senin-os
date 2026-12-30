use senin_files::Operation;
use std::{env, fs, io, os::unix::fs::symlink};

// This integration test has its own process and private home.
#[test]
fn prevent_losing_home_data_through_files_or_desktop() -> io::Result<()> {
    let home = env::temp_dir().join(format!("senin-guard-{}", std::process::id()));
    fs::create_dir(&home)?;
    env::set_var("HOME", &home);
    env::set_var("XDG_DATA_HOME", home.join(".local/share"));
    let socket = home.join("display");
    let cookies = home.join(".config/BraveSoftware/Brave-Browser/Default/Cookies");
    fs::create_dir_all(cookies.parent().unwrap())?;
    fs::write(&cookies, b"test")?;
    fs::create_dir_all(home.join(".local/share/keyrings"))?;
    fs::create_dir_all(home.join(".local/bin"))?;
    fs::write(home.join(".local/bin/discord"), b"launcher")?;
    let docs = home.join("Documents");
    fs::create_dir(&docs)?;
    let note = docs.join("note");
    fs::write(&note, b"keep")?;
    let link = docs.join("profile");
    symlink(cookies.parent().unwrap(), &link)?;
    for item in [
        home.clone(),
        home.join(".config"),
        home.join(".local"),
        home.join(".local/bin/discord"),
        home.join(".local/share/keyrings"),
        cookies.clone(),
        link.join("Cookies"),
        docs.join("../.config"),
    ] {
        assert!(Operation::Trash(vec![note.clone(), item.clone()])
            .run(&socket)
            .is_err());
        assert!(note.exists());
        assert!(Operation::Rename {
            source: item.clone(),
            name: "gone".into()
        }
        .run(&socket)
        .is_err());
        assert!(Operation::Transfer {
            sources: vec![item],
            directory: docs.clone(),
            cut: true
        }
        .run(&socket)
        .is_err());
    }
    Operation::Transfer {
        sources: vec![cookies.clone()],
        directory: docs.clone(),
        cut: false,
    }
    .run(&socket)?;
    Operation::Trash(vec![link]).run(&socket)?;
    assert!(cookies.exists() && docs.join("Cookies").exists());
    fs::remove_dir_all(home)
}
