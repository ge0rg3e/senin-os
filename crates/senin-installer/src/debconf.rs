//! cdebconf's passthrough frontend. Each GO waits for an explicit UI response.
//! Values are never logged or placed in command line arguments.
use senin_display::Event;
use std::{
    collections::HashMap,
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::{
        fs::DirBuilderExt,
        net::{UnixListener, UnixStream},
    },
    process::Command,
    sync::mpsc::{self, Sender},
    thread,
    time::Duration,
};

pub enum Message {
    Display(io::Result<Event>),
    Ask(Vec<Question>, bool, Sender<Option<Vec<Question>>>),
    Progress(Progress),
    End(bool),
}

#[derive(Clone, Default)]
pub struct Progress {
    pub title: String,
    pub info: String,
    pub tag: String,
    min: i64,
    max: i64,
    value: i64,
}
impl Progress {
    pub fn fraction(&self) -> Option<f32> {
        (self.max > self.min)
            .then(|| ((self.value - self.min) as f32 / (self.max - self.min) as f32).clamp(0., 1.))
    }
}

#[derive(Default)]
pub struct Question {
    pub tag: String,
    pub kind: String,
    pub label: String,
    pub detail: String,
    pub choices: Vec<String>,
    pub keys: Vec<String>,
    pub value: String,
}
fn choices(raw: &str) -> Vec<String> {
    let mut list = Vec::new();
    let mut part = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if matches!(chars.peek(), Some(',' | ' ')) => part.push(chars.next().unwrap()),
            ',' => {
                list.push(part.trim().to_owned());
                part.clear();
            }
            _ => part.push(c),
        }
    }
    if !part.is_empty() {
        list.push(part.trim().to_owned());
    }
    list
}
impl Question {
    pub fn dangerous(&self) -> bool {
        self.tag.starts_with("partman") && self.kind == "boolean"
    }
    pub fn network_failure(&self) -> bool {
        let text = format!("{} {} {}", self.tag, self.label, self.detail).to_ascii_lowercase();
        text.contains("dhcp") || text.contains("network autoconfiguration failed")
    }
    fn prepare(&mut self) {
        if self.network_failure() && (self.kind == "error" || self.choices.is_empty()) {
            self.label = "Network unavailable".into();
            self.detail = "No DHCP server responded. You can continue without network access in the live session.".into();
        }
        if self.kind == "boolean" {
            self.keys = vec!["false".into(), "true".into()];
            self.choices = vec!["No".into(), "Yes".into()];
            if self.dangerous() {
                self.value = "false".into();
            }
        }
        if self.keys.len() != self.choices.len() {
            self.choices = self.keys.clone();
        }
        if self.kind == "password" {
            self.value.clear();
        }
        if matches!(self.kind.as_str(), "select" | "boolean") && !self.keys.contains(&self.value) {
            self.value = self.keys.first().cloned().unwrap_or_default();
        }
    }
    pub fn selected(&self, idx: usize) -> bool {
        if self.kind == "multiselect" {
            choices(&self.value).contains(&self.keys[idx])
        } else {
            self.keys[idx] == self.value
        }
    }
    pub fn choose(&mut self, idx: usize) {
        if self.kind == "multiselect" {
            let mut selected = choices(&self.value);
            let key = &self.keys[idx];
            if selected.contains(key) {
                selected.retain(|v| v != key)
            } else {
                selected.push(key.clone())
            }
            self.value = selected
                .iter()
                .map(|s| s.replace(',', "\\,"))
                .collect::<Vec<_>>()
                .join(", ");
        } else {
            self.value = self.keys[idx].clone();
        }
    }
}

fn split(s: &str) -> (&str, &str) {
    s.split_once(' ').unwrap_or((s, ""))
}
fn number(s: &str) -> i64 {
    s.parse::<i32>().unwrap_or_default().into()
}

pub(super) fn converse(stream: UnixStream, tx: Sender<Message>) -> io::Result<()> {
    let mut socket = BufReader::new(stream);
    let mut data = HashMap::<String, Question>::new();
    let mut batch = Vec::new();
    let mut back = false;
    let mut progress = Progress::default();
    let mut title = String::new();
    let mut continuation = None;
    loop {
        let mut line = String::new();
        if socket.by_ref().take(1 << 20).read_line(&mut line)? == 0 {
            return Ok(());
        }
        if !line.ends_with('\n') {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let line = line.trim_end_matches(['\n', '\r']);
        let (cmd, args) = split(line);
        // In cdebconf 0.280 DATA can span physical lines. A continuation
        // belongs to the previous field and must not receive another reply.
        if !matches!(
            cmd,
            "CAPB" | "TITLE" | "DATA" | "SET" | "SUBST" | "INPUT" | "GO" | "GET" | "PROGRESS"
        ) {
            if let Some((id, extended)) = &continuation {
                if let Some(q) = data.get_mut(id) {
                    let field = if *extended {
                        &mut q.detail
                    } else {
                        &mut q.label
                    };
                    field.push('\n');
                    field.push_str(line);
                }
            }
            continue;
        }
        continuation = None;
        let (tag, rest) = split(args);
        let mut response = "0".to_owned();
        match cmd {
            "CAPB" => {
                back = tag == "backup";
                response = "0 backup".into();
            }
            "TITLE" => title = args.to_owned(),
            "DATA" => {
                let (name, value) = split(rest);
                if matches!(name, "description" | "extended_description") {
                    continuation = Some((tag.to_owned(), name == "extended_description"));
                }
                let q = data.entry(tag.into()).or_default();
                match name {
                    "type" => {
                        *q = Question {
                            tag: tag.into(),
                            kind: value.into(),
                            ..Default::default()
                        }
                    }
                    "description" => q.label = value.replace("\\n", "\n"),
                    "extended_description" => q.detail = value.replace("\\n", "\n"),
                    "choices" => q.choices = choices(value),
                    "choices-c" => q.keys = choices(value),
                    _ => {}
                }
            }
            "SET" => {
                if let Some(q) = data.get_mut(tag) {
                    q.value = rest.to_owned();
                }
            }
            "SUBST" => {} // DATA already contains the expanded strings.
            "INPUT" => {
                let mut q = data.remove(rest).ok_or(io::ErrorKind::InvalidData)?;
                q.prepare();
                batch.push(q);
            }
            "GO" if !batch.is_empty() => {
                let (answer, rx) = mpsc::channel();
                let request = Message::Ask(std::mem::take(&mut batch), back, answer);
                if tx.send(request).is_err() {
                    return Err(io::ErrorKind::BrokenPipe.into());
                }
                match rx.recv().map_err(|_| io::ErrorKind::BrokenPipe)? {
                    Some(items) => {
                        for q in items {
                            data.insert(q.tag.clone(), q);
                        }
                    }
                    None => response = "30 backup".into(),
                }
            }
            "GET" => {
                response = match data.remove(tag) {
                    Some(q) => format!("0 {}", q.value),
                    None => "10 unknown question".into(),
                }
            }
            "PROGRESS" => {
                match tag {
                    "START" => {
                        let (lo, rest) = split(rest);
                        let (hi, id) = split(rest);
                        progress = Progress {
                            tag: id.into(),
                            min: number(lo),
                            max: number(hi),
                            value: number(lo),
                            title: data
                                .remove(id)
                                .map(|q| q.label)
                                .unwrap_or_else(|| title.clone()),
                            info: String::new(),
                        };
                    }
                    "STEP" => progress.value = progress.value.saturating_add(number(rest)),
                    "SET" => progress.value = number(rest),
                    "INFO" => {
                        progress.info = data.remove(rest).map(|q| q.label).unwrap_or_default()
                    }
                    "STOP" => {
                        progress = Progress {
                            title: title.clone(),
                            ..Default::default()
                        }
                    }
                    _ => {}
                }
                let _ = tx.send(Message::Progress(progress.clone()));
            }
            _ => continue,
        }
        response.push('\n');
        socket.get_mut().write_all(response.as_bytes())?;
    }
}

pub fn start(tx: Sender<Message>) {
    thread::spawn(move || {
        let ok = run(&tx).unwrap_or(false);
        let _ = tx.send(Message::End(ok));
    });
}
fn run(tx: &Sender<Message>) -> io::Result<bool> {
    let mut nonce = [0u8; 16];
    fs::File::open("/dev/urandom")?.read_exact(&mut nonce)?;
    let id = format!("{:032x}", u128::from_ne_bytes(nonce));
    let dir = format!("/tmp/senin-di-{id}");
    let path = format!("{dir}/frontend");
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let result = (|| {
        let listener = UnixListener::bind(&path)?;
        listener.set_nonblocking(true)?;
        let mut child = Command::new("/usr/local/libexec/senin-live/launch")
            .arg(id)
            .spawn()?;
        loop {
            match listener.accept() {
                Ok((s, _)) => {
                    s.set_nonblocking(false)?;
                    let sender = tx.clone();
                    thread::spawn(move || {
                        let _ = converse(s, sender);
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if let Some(status) = child.try_wait()? {
                        return Ok(status.success());
                    }
                    thread::sleep(Duration::from_millis(40));
                }
                Err(e) => return Err(e),
            }
        }
    })();
    let _ = fs::remove_file(path);
    let _ = fs::remove_dir(dir);
    result
}
