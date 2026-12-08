use std::{
    fs,
    mem::MaybeUninit,
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) fn network_connected() -> bool {
    fs::read_dir("/sys/class/net").is_ok_and(|interfaces| {
        interfaces.flatten().any(|entry| {
            entry.file_name() != "lo"
                && fs::read_to_string(entry.path().join("operstate"))
                    .is_ok_and(|state| state.trim() == "up")
        })
    })
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEK: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Clock {
    month: usize,
    date: i32,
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
            month: time.tm_mon as usize,
            date: time.tm_mday,
            weekday: (time.tm_wday as usize + 6) % 7,
            hour: time.tm_hour,
            minute: time.tm_min,
        })
    }

    pub(super) fn headline(self, full: bool) -> String {
        let time = format!("{:02}:{:02}", self.hour, self.minute);
        if full {
            format!(
                "{} {:02} {}   {time}",
                WEEK[self.weekday],
                self.date,
                &MONTHS[self.month][..3]
            )
        } else {
            time
        }
    }
}
