use super::Shell;
use std::{
    path::Path,
    process::{Child, Command},
    time::{Duration, Instant},
};
use x11rb::{
    connection::Connection,
    protocol::{screensaver, xproto::*, Event},
    rust_connection::RustConnection,
};

pub(super) struct Locker {
    connection: RustConnection,
    root: u32,
    watcher: Child,
    next_check: Instant,
    slept: bool,
    lock_minutes: u8,
}

impl Locker {
    pub fn start(shell: &Shell, wallpaper: &Path) -> Result<Self, crate::Error> {
        let (connection, screen) = x11rb::connect(None)?;
        let setup = connection.setup();
        let root = setup.roots[screen].root;
        screensaver::query_version(&connection, 1, 1)?.reply()?;
        connection.force_screen_saver(ScreenSaver::RESET)?.check()?;
        // Reserve Super+L across native and external X11 windows, including Caps/Num Lock.
        let first = setup.min_keycode;
        let keys = connection
            .get_keyboard_mapping(first, setup.max_keycode - first + 1)?
            .reply()?;
        if let Some(index) = keys
            .keysyms
            .chunks(keys.keysyms_per_keycode as usize)
            .position(|k| k[0] == u32::from(b'l'))
        {
            for extra in [
                ModMask::default(),
                ModMask::LOCK,
                ModMask::M2,
                ModMask::LOCK | ModMask::M2,
            ] {
                if let Err(error) = connection
                    .grab_key(
                        false,
                        root,
                        ModMask::M4 | extra,
                        first + index as u8,
                        GrabMode::ASYNC,
                        GrabMode::ASYNC,
                    )?
                    .check()
                {
                    tracing::warn!(%error,"Super+L is already bound");
                }
            }
        }
        let lock_minutes = shell.preferences.current.lock_minutes;
        set_timeout(&connection, lock_minutes)?;
        let watcher = Command::new("/usr/bin/xss-lock")
            .args(["--transfer-sleep-lock", "--", "/usr/bin/xsecurelock"])
            .env("XSECURELOCK_AUTH", "/usr/libexec/xsecurelock/auth_senin")
            .env(
                "XSECURELOCK_GLOBAL_SAVER",
                "/usr/libexec/xsecurelock/saver_senin",
            )
            .env("XSECURELOCK_DISCARD_FIRST_KEYPRESS", "0")
            .env("SENIN_LOCK_WALLPAPER", wallpaper.canonicalize()?)
            .spawn()?;
        Ok(Self {
            connection,
            root,
            watcher,
            next_check: Instant::now(),
            slept: false,
            lock_minutes,
        })
    }

    pub fn active(&mut self) -> bool {
        matches!(self.watcher.try_wait(), Ok(None))
    }

    pub fn lock_now(&self) -> Result<(), crate::Error> {
        self.connection
            .force_screen_saver(ScreenSaver::ACTIVE)?
            .check()?;
        Ok(())
    }

    pub fn poll(&mut self, lock: u8, sleep: u8) -> Result<(bool, bool), crate::Error> {
        let mut requested = false;
        while let Some(event) = self.connection.poll_for_event()? {
            if matches!(event, Event::KeyPress(_)) {
                requested = true;
            }
        }
        if requested {
            self.connection
                .force_screen_saver(ScreenSaver::ACTIVE)?
                .check()?;
        }
        if lock != self.lock_minutes {
            set_timeout(&self.connection, lock)?;
            self.lock_minutes = lock;
        }
        let now = Instant::now();
        if sleep == 0 || now < self.next_check {
            return Ok((requested, false));
        }
        self.next_check = now + Duration::from_secs(3);
        let info = screensaver::query_info(&self.connection, self.root)?.reply()?;
        let idle = info.ms_since_user_input >= u32::from(sleep) * 60_000;
        let suspend = idle && !self.slept;
        self.slept = idle;
        Ok((requested, suspend))
    }
}

fn set_timeout(connection: &RustConnection, minutes: u8) -> Result<(), crate::Error> {
    connection
        .set_screen_saver(
            i16::from(minutes) * 60,
            0,
            Blanking::NOT_PREFERRED,
            Exposures::ALLOWED,
        )?
        .check()?;
    Ok(())
}

impl Drop for Locker {
    fn drop(&mut self) {
        let _ = self.watcher.kill();
        let _ = self.watcher.wait();
    }
}
