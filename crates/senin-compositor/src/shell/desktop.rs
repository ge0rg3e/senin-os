use std::{
    fs,
    mem::MaybeUninit,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Network {
    Offline,
    Wired,
    Wifi,
}

pub(crate) fn network_connected() -> bool {
    network() != Network::Offline
}

pub(super) fn network() -> Network {
    let mut result = Network::Offline;
    if let Ok(interfaces) = fs::read_dir("/sys/class/net") {
        for entry in interfaces.flatten() {
            if entry.file_name() == "lo"
                || !fs::read_to_string(entry.path().join("operstate"))
                    .is_ok_and(|state| state.trim() == "up")
            {
                continue;
            }
            if entry.path().join("wireless").is_dir() || entry.path().join("phy80211").exists() {
                return Network::Wifi;
            }
            result = Network::Wired;
        }
    }
    result
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Clock {
    pub(super) year: i32,
    pub(super) month: i32,
    pub(super) day: i32,
    weekday: usize,
    hour: i32,
    minute: i32,
}

impl Clock {
    pub fn now() -> Option<Self> {
        let seconds = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        let timestamp = libc::time_t::try_from(seconds).ok()?;
        let mut local = MaybeUninit::<libc::tm>::uninit();
        // localtime_r writes the time fields using the guest's configured timezone.
        let result = unsafe { libc::localtime_r(&timestamp, local.as_mut_ptr()) };
        if result.is_null() {
            return None;
        }
        let time = unsafe { local.assume_init() };
        Some(Self {
            year: time.tm_year + 1900,
            month: time.tm_mon + 1,
            day: time.tm_mday,
            weekday: time.tm_wday as usize,
            hour: time.tm_hour,
            minute: time.tm_min,
        })
    }

    pub(crate) fn login_date(self) -> String {
        let day = [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ][self.weekday];
        let month = super::notifications::MONTHS[(self.month - 1) as usize];
        format!("{day}, {month} {}", self.day)
    }

    pub(crate) fn time_24h(self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    pub(super) fn taskbar(self, clock_24_hour: bool, date_format: u8) -> [String; 2] {
        let hour = (self.hour + 11) % 12 + 1;
        let period = if self.hour < 12 { "AM" } else { "PM" };
        [
            if clock_24_hour {
                self.time_24h()
            } else {
                format!("{hour}:{:02} {period}", self.minute)
            },
            match date_format {
                4 => format!(
                    "{} {}",
                    self.day,
                    &super::notifications::MONTHS[(self.month - 1) as usize][..3]
                ),
                1 => format!("{:02}.{:02}.{:04}", self.day, self.month, self.year),
                2 => format!("{:02}/{:02}/{:04}", self.day, self.month, self.year),
                3 => format!("{:04}-{:02}-{:02}", self.year, self.month, self.day),
                _ => format!("{}/{}/{:04}", self.month, self.day, self.year),
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::Clock;

    #[test]
    fn taskbar_uses_unpadded_date_and_twelve_hour_time() {
        let clock = Clock {
            year: 2026,
            month: 12,
            day: 9,
            weekday: 3,
            hour: 10,
            minute: 9,
        };
        assert_eq!(clock.login_date(), "Wednesday, December 9");
        assert_eq!(clock.taskbar(false, 0), ["10:09 AM", "12/9/2026"]);
        assert_eq!(clock.taskbar(true, 1), ["10:09", "09.12.2026"]);
        assert_eq!(clock.taskbar(true, 2)[1], "09/12/2026");
        assert_eq!(clock.taskbar(true, 3)[1], "2026-12-09");
        assert_eq!(Clock { hour: 0, ..clock }.taskbar(false, 0)[0], "12:09 AM");
        assert_eq!(Clock { hour: 12, ..clock }.taskbar(false, 0)[0], "12:09 PM");
        assert_eq!(Clock { hour: 23, ..clock }.taskbar(false, 0)[0], "11:09 PM");
    }
}
