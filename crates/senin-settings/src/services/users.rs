use super::{Action, Result, Row};
use std::{
    env, fs,
    io::{self, Write},
    process::Command,
};

pub(super) fn list() -> Result<Vec<Row>> {
    let uid = rustix::process::geteuid().as_raw();
    let minimum = fs::read_to_string("/etc/login.defs")
        .unwrap_or_default()
        .lines()
        .find_map(|line| {
            let mut words = line.split_whitespace();
            (words.next()? == "UID_MIN").then(|| words.next()?.parse().ok())?
        })
        .unwrap_or(1000);
    let accounts = fs::read_to_string("/etc/passwd").map_err(|e| e.to_string())?;
    Ok(rows(&accounts, uid, minimum))
}

fn rows(accounts: &str, uid: u32, minimum: u32) -> Vec<Row> {
    let mut users = vec![Row {
        title: "New local account".into(),
        detail: "Requires administrator access".into(),
        button: "Add User",
        action: Action::AddUser,
    }];
    for line in accounts.lines() {
        let fields: Vec<_> = line.split(':').collect();
        let [login, _, id, _, name, _, shell] = fields.as_slice() else {
            continue;
        };
        let Ok(id) = id.parse::<u32>() else { continue };
        if !(minimum.max(1)..65534).contains(&id)
            || shell.ends_with("/nologin")
            || shell.ends_with("/false")
            || login.is_empty()
            || login.starts_with('-')
            || login.chars().any(char::is_control)
        {
            continue;
        }
        let full = name.split(',').next().unwrap_or_default().trim();
        users.push(Row {
            title: if full.is_empty() { *login } else { full }.into(),
            detail: if uid == id {
                format!("{login}  ·  Signed in")
            } else {
                format!("{login}  ·  Local account")
            },
            button: if uid == id { "Change" } else { "Reset" },
            action: Action::Password(id, (*login).into()),
        });
    }
    users
}

pub(super) fn open(action: Action) -> Result<String> {
    let settings = env::current_exe().map_err(|e| e.to_string())?;
    let mut terminal = Command::new(settings.with_file_name("senin-terminal"));
    terminal.arg("--exec").arg(settings).arg("--account-task");
    match action {
        Action::AddUser => {
            terminal.arg("add");
        }
        Action::Password(uid, login) => {
            terminal.arg("password").arg(uid.to_string()).arg(login);
        }
        _ => return Err("Unknown account action".into()),
    }
    terminal
        .spawn()
        .map_err(|e| e.to_string())
        .map(|mut child| {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            "Continue in Terminal, then refresh this list.".into()
        })
}

fn valid_login(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.as_bytes()[0].is_ascii_lowercase()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

// Only the username crosses this boundary. Debian's interactive tools own
// authentication and password entry on the terminal's pseudo-TTY.
fn task(args: &[String]) -> std::result::Result<(), crate::Error> {
    let mut command = match args {
        [op] if op == "add" => {
            println!("Create a local account. Administrator access is required.");
            print!("New username (leave blank to cancel): ");
            io::stdout().flush()?;
            let mut line = String::new();
            io::stdin().read_line(&mut line)?;
            let login = line.trim();
            if login.is_empty() {
                return Ok(());
            }
            if !valid_login(login) {
                return Err("Use up to 32 lowercase letters, digits, underscores or hyphens. Start with a letter.".into());
            }
            let mut add = Command::new("/usr/bin/sudo");
            add.args(["--", "/usr/sbin/adduser", login]);
            add
        }
        [op, uid, login] if op == "password" => {
            let uid = uid.parse::<u32>()?;
            if !list()?
                .iter()
                .any(|row| row.action == Action::Password(uid, login.clone()))
            {
                return Err("Account changed. Refresh the list.".into());
            }
            if uid == rustix::process::geteuid().as_raw() {
                println!("Change your password for {login}.");
                Command::new("/usr/bin/passwd")
            } else {
                println!("Reset the password for {login}. Administrator access is required.");
                let mut reset = Command::new("/usr/bin/sudo");
                reset.args(["--", "/usr/bin/passwd", login]);
                reset
            }
        }
        _ => return Err("Invalid account action".into()),
    };
    if !command.status()?.success() {
        return Err("Account task did not complete. Check the messages above.".into());
    }
    Ok(())
}

pub(crate) fn account_task() -> std::result::Result<(), crate::Error> {
    if env::var_os("SENIN_SESSION").is_none() {
        return Err("Account actions require a desktop session".into());
    }
    if let Err(error) = task(&env::args().skip(2).collect::<Vec<_>>()) {
        eprintln!("{error}");
    }
    println!("Press Enter to close.");
    io::stdin().read_line(&mut String::new())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_list_excludes_services_and_marks_current_user() {
        let accounts = "root:x:0:0::/root:/bin/bash\nana:x:1000:1000:Ana M.,,,:/home/ana:/bin/bash\nsvc:x:1002:1002::/:/usr/sbin/nologin\nbob:x:1200:1200::/home/bob:/bin/sh\n";
        let rows = rows(accounts, 1000, 1000);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].title, "Ana M.");
        assert_eq!(rows[1].button, "Change");
        assert_eq!(rows[2].button, "Reset");
    }
    #[test]
    fn creation_accepts_only_portable_usernames() {
        assert!(valid_login("ana-01_test"));
        for invalid in ["", "-h", "../ana", "a b", "a;b", "A", &"a".repeat(33)] {
            assert!(!valid_login(invalid));
        }
    }
}
