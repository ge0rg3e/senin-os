use anyhow::{bail, ensure, Context, Result};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::{fs::OpenOptionsExt, io::AsRawFd},
    thread::sleep,
    time::{Duration, Instant},
};
#[path = "lighting.rs"]
mod lighting;
#[path = "models.rs"]
mod models;
use Kind::*;
#[path = "descriptor.rs"]
mod descriptor;
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Keyboard(u8, u8, bool),
    Mouse(u8, u16, bool, bool, bool),
    Sabre(u16),
    Pulsar(bool),
    Redragon,
    G213,
    G815,
    G915,
    RomerG,
    G910Spark,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub product: String,
    pub name: String,
    pub path: String,
    pub root: String,
    pub kind: Kind,
    pub pid: u16,
    pub vendor: u16,
    pub access: bool,
}
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize, Eq, PartialEq)]
pub enum Fx {
    Static,
    Breathe,
    Spectrum,
    Wave,
    Reactive,
    Ripple,
    Stars,
    Off,
}
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize, Eq, PartialEq)]
pub struct Light {
    pub fx: Fx,
    pub color: u32,
    pub brightness: u8,
    pub speed: u8,
    pub left: bool,
}
impl Default for Light {
    fn default() -> Self {
        Self {
            fx: Fx::Static,
            color: 0xffffff,
            brightness: 100,
            speed: 2,
            left: false,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Light(Light),
    Dpi(u16, Option<usize>),
    Rate(u16),
    Game(bool),
    Lift(u8),
    Sleep(u16),
    Option(u8, u8),
    Status,
    Stage(u8),
    Zones([[u8; 3]; 4], bool),
    Hardware,
}
fn nodes() -> Vec<(String, String, u8, u16, u16, Vec<u8>)> {
    fs::read_dir("/sys/class/hidraw")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let dir = e.path().join("device").canonicalize().ok()?;
            let props = fs::read_to_string(dir.join("uevent")).ok()?;
            let mut ids = props
                .lines()
                .find_map(|s| s.strip_prefix("HID_ID="))?
                .split(':')
                .skip(1);
            let mut id = || u16::from_str_radix(ids.next()?, 16).ok();
            let iface = u8::from_str_radix(
                fs::read_to_string(dir.join("../bInterfaceNumber"))
                    .ok()?
                    .trim(),
                16,
            )
            .ok()?;
            Some((
                format!("/dev/{}", e.file_name().to_str()?),
                dir.parent()?.parent()?.to_str()?.into(),
                iface,
                id()?,
                id()?,
                fs::read(dir.join("report_descriptor")).ok()?,
            ))
        })
        .collect()
}
pub fn scan() -> Vec<Device> {
    let mut out = vec![];
    for (path, root, i, v, p, desc) in nodes() {
        let Some((name, kind)) = models::lookup(v, p) else {
            continue;
        };
        let has = |bytes: &[u8]| desc.windows(bytes.len()).any(|w| w == bytes);
        let report = |kind, id, len| descriptor::bytes(&desc, kind, id) == Some(len);
        if match kind {
            Keyboard(index, ..) => index == i && report(0xb0, 0, 90),
            Mouse(..) => report(0xb0, 0, 90),
            Sabre(_) => i == 1 && has(&[6, 194, 255]) && report(0x90, 0, 64),
            Pulsar(_) => report(0x90, 8, 16) && report(0x80, 8, 16),
            Redragon => has(&[6, 28, 255]) && report(0x90, 4, 63),
            _ => report(0x90, 17, 19),
        } {
            let access = open(&path).is_ok();
            let usb = std::path::Path::new(&root);
            let vendor = fs::read_to_string(usb.join("manufacturer")).unwrap_or_default();
            let model = fs::read_to_string(usb.join("product")).unwrap_or_default();
            let product = usb_name(&vendor, &model, name);
            let display = if matches!(kind, Pulsar(_) | Redragon) {
                product.clone()
            } else {
                name.into()
            };
            out.push(Device {
                product,
                name: display,
                pid: p,
                vendor: v,
                path,
                root,
                kind,
                access,
            })
        }
    }
    out.sort_by_key(|d| d.name.clone());
    out
}
fn open(path: &str) -> Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .with_context(|| format!("{path} • check udev permissions"))
}
fn send(mut f: &File, p: &[u8]) -> Result<()> {
    ensure!(f.write(p)? == p.len(), "Incomplete HID write");
    Ok(())
}
fn reply(mut f: &File, accept: impl Fn(&[u8]) -> bool) -> Result<Vec<u8>> {
    let start = Instant::now();
    let mut b = [0; 128];
    while start.elapsed() < Duration::from_millis(1200) {
        match f.read(&mut b) {
            Ok(0) => bail!("Disconnected"),
            Ok(n) if accept(&b[..n]) => return Ok(b[..n].to_vec()),
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => sleep(Duration::from_millis(2)),
            Err(e) => return Err(e.into()),
        }
    }
    bail!("Device did not respond")
}
fn razer_packet(tid: u8, class: u8, id: u8, data: &[u8]) -> [u8; 91] {
    let mut b = [0; 91];
    b[2] = tid;
    b[6..9].copy_from_slice(&[data.len() as u8, class, id]);
    b[9..9 + data.len()].copy_from_slice(data);
    b[89] = b[3..89].iter().fold(0, |x, y| x ^ y);
    b
}
fn razer(f: &File, tid: u8, class: u8, id: u8, data: &[u8]) -> Result<[u8; 91]> {
    // Keep streamed lighting frames from consuming a status reply.
    static TRANSACTION: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = TRANSACTION.lock().unwrap();
    let mut b = razer_packet(tid, class, id, data);
    // Linux HIDIOCSFEATURE / HIDIOCGFEATURE, including the zero report ID.
    let ioctl = |cmd: libc::c_ulong, p: &mut [u8; 91]| -> Result<i32> {
        let n = unsafe { libc::ioctl(f.as_raw_fd(), cmd, p.as_mut_ptr()) };
        if n < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(n)
    };
    let mut last = [0; 4];
    // The device can return an earlier command or stay busy during a mode switch.
    for attempt in 0..4 {
        ioctl(0xc05b4806, &mut b)?;
        for _ in 0..if attempt == 3 { 100 } else { 25 } {
            sleep(Duration::from_millis(2));
            let mut r = [0; 91];
            let n = ioctl(0xc05b4807, &mut r)?;
            last = [r[1], r[2], r[7], r[8]];
            if n < 91 || r[1] == 1 || r[2] != tid || r[7..9] != [class, id] {
                continue;
            }
            ensure!(r[1] == 2, "Razer command rejected ({})", r[1]);
            return Ok(r);
        }
        #[cfg(test)]
        eprintln!("Retry command {class:02x}:{id:02x}, last {last:02x?}");
    }
    bail!("Razer {class:02x}:{id:02x} timed out (last header {last:02x?})")
}
impl Device {
    pub fn game_mode(&self) -> Result<bool> {
        let Keyboard(_, t, _) = self.kind else {
            bail!("Game mode unavailable")
        };
        ensure!(scan().contains(self), "Keyboard disconnected");
        let reply = razer(&open(&self.path)?, t, 3, 0x80, &[1, 8, 0])?;
        match reply[11] {
            0 => Ok(false),
            1 => Ok(true),
            other => bail!("Unknown game mode value {other}"),
        }
    }
    pub fn keyboard_brightness(&self) -> Result<u8> {
        let Keyboard(_, t, extended) = self.kind else {
            bail!("Brightness read unavailable")
        };
        ensure!(scan().contains(self), "Keyboard disconnected");
        let (c, i) = if extended { (15, 132) } else { (3, 131) };
        let value = razer(&open(&self.path)?, t, c, i, &[1, 5, 0])?[11];
        Ok(((value as u16 * 100 + 127) / 255) as u8)
    }
    pub fn mouse_status(&self) -> Result<(u16, String)> {
        let Mouse(t, ..) = self.kind else {
            bail!("Mouse unavailable")
        };
        ensure!(scan().contains(self), "Mouse disconnected");
        let f = open(&self.path)?;
        self.read_mouse(&f, t, None)
    }
    fn read_mouse(&self, f: &File, t: u8, expected: Option<u16>) -> Result<(u16, String)> {
        let store = (self.pid != 0x0084) as u8;
        let r = razer(f, t, 4, 133, &[store, 0, 0, 0, 0, 0, 0])?;
        let dpi = u16::from_be_bytes([r[10], r[11]]);
        if let Some(value) = expected {
            ensure!(
                value == dpi && r[10..12] == r[12..14],
                "DPI readback mismatch"
            );
        }
        let battery = razer(f, t, 7, 128, &[0, 0])
            .map(|b| format!("   •   Battery {}%", b[10] as u16 * 100 / 255))
            .unwrap_or_default();
        Ok((dpi, format!("{dpi} DPI{battery}")))
    }
    pub fn apply(&self, a: Action) -> Result<String> {
        ensure!(scan().contains(self), "Device changed • reopen the device");
        let f = open(&self.path)?;
        use Action::*;
        match self.kind {
            Sabre(max) => return self.sabre(&f, max, a),
            Pulsar(vgn) => return pulsar(&f, vgn, a),
            Keyboard(_, t, _) | Mouse(t, ..) => {
                let cmd = |c, i, d: &[u8]| razer(&f, t, c, i, d);
                match a {
                    Light(l) => lighting::apply(&f, self.kind, l)?,
                    Game(on) => {
                        cmd(3, 0, &[1, 8, on as u8])?;
                        ensure!(self.game_mode()? == on, "Game mode change not confirmed");
                    }
                    Status if matches!(self.kind, Keyboard(..)) => {
                        let brightness = self.keyboard_brightness()?;
                        let game = match self.game_mode() {
                            Ok(true) => "On",
                            Ok(false) => "Off",
                            Err(_) => "Unavailable",
                        };
                        return Ok(format!("Brightness {brightness}%   •   Game mode {game}"));
                    }
                    Dpi(d, _) => {
                        ensure!(matches!(self.kind,Mouse(_,max,..) if (100..=max).contains(&d)));
                        let [h, l] = d.to_be_bytes();
                        cmd(4, 5, &[(self.pid != 0x0084) as u8, h, l, h, l, 0, 0])?;
                        return Ok(self.read_mouse(&f, t, Some(d))?.1);
                    }
                    Rate(h) => {
                        if matches!(self.kind, Mouse(_, _, true, ..)) {
                            cmd(0, 64, &[0, (8000 / h) as u8])?;
                        } else {
                            cmd(0, 5, &[(1000 / h) as u8])?;
                        }
                    }
                    Lift(v) => {
                        cmd(11, 11, &[0, 4, 1, v])?;
                    }
                    Sleep(v) => {
                        cmd(7, 3, &v.to_be_bytes())?;
                    }
                    _ => bail!("Unsupported command"),
                }
            }
            _ => {
                if let Light(l) = a {
                    lighting::apply(&f, self.kind, l)?
                } else {
                    bail!("Unsupported command")
                }
            }
        }
        Ok(format!("Applied to {}", self.name))
    }
    fn sabre_input(&self) -> Result<File> {
        open(
            &nodes()
                .into_iter()
                .find(|n| n.1 == self.root && n.2 == 0)
                .context("Missing reply interface")?
                .0,
        )
    }
    pub fn stages(&self) -> Result<Stages> {
        ensure!(
            matches!(self.kind, Sabre(_)) && scan().contains(self),
            "SABRE is unavailable"
        );
        let _guard = SABRE_LOCK.lock().unwrap();
        let f = open(&self.path)?;
        let input = self.sabre_input()?;
        let read = |slot, store| sabre_read(&f, &input, slot, store);
        let mask = read(5, 1)?[4];
        let mut dpi = [0; 6];
        let mut colors = [[0; 3]; 6];
        for i in 0..6 {
            let stage = read(208 + i as u8, 1)?;
            dpi[i] = u16::from_le_bytes([stage[5], stage[6]]);
            colors[i].copy_from_slice(&stage[9..12]);
        }
        let current = read(2, 0)?[4] as usize;
        ensure!(current < 6, "Invalid stage");
        let mut zones = [[0; 3]; 4];
        zones[2] = colors[current];
        for (slot, i) in [(16, 0), (17, 1), (18, 3)] {
            zones[i].copy_from_slice(&read(slot, 1)?[4..7]);
        }
        Ok(Stages {
            dpi,
            mask,
            current,
            zones,
        })
    }
    fn sabre(&self, f: &File, max: u16, a: Action) -> Result<String> {
        let _guard = SABRE_LOCK.lock().unwrap();
        let write = |p: &[u8]| sabre_write(f, p);
        match a {
            Action::Light(l) => {
                write(&[7, 5, 2, 0, 1])?;
                let mut p = vec![7, 34, 4, 1];
                for i in 1..=4 {
                    p.push(i);
                    p.extend(l.scaled())
                }
                write(&p)
            }
            Action::Zones(colors, save) => {
                if save {
                    for (slot, zone) in [(16, 0), (17, 1), (18, 3)] {
                        let [r, g, b] = colors[zone];
                        write(&[7, 19, slot, 1, r, g, b])?;
                    }
                }
                write(&[7, 5, 2, 0, 1])?;
                if save {
                    write(&[7, 5, 1, 0, 1])
                } else {
                    let mut p = vec![7, 34, 4, 1];
                    for (i, c) in colors.iter().enumerate() {
                        p.push(i as u8 + 1);
                        p.extend(c)
                    }
                    write(&p)
                }
            }
            Action::Hardware => write(&[7, 5, 1, 0, 1]),
            _ => {
                let input = self.sabre_input()?;
                let get = |slot, store| sabre_read(f, &input, slot, store);
                let stage = get(2, 0)?[4];
                ensure!(stage < 6);
                if matches!(a, Action::Status) {
                    let v = get(208 + stage, 1)?;
                    return Ok(format!(
                        "Stage {stage}   •   {} DPI",
                        u16::from_le_bytes([v[5], v[6]])
                    ));
                }
                match a {
                    Action::Stage(s) => {
                        ensure!(s < 6 && get(5, 1)?[4] & (1 << s) != 0, "Stage is disabled");
                        write(&[7, 19, 2, 0, s])
                    }
                    Action::Dpi(d, expected) => {
                        ensure!(
                            expected == Some(stage as usize),
                            "DPI stage changed. Reopen the device."
                        );
                        ensure!(d >= 50 && d <= max && d % 50 == 0);
                        let profile = get(208 + stage, 1)?;
                        let [lo, hi] = d.to_le_bytes();
                        for store in [1, 0] {
                            write(&[
                                7,
                                19,
                                208 + stage,
                                store,
                                0,
                                lo,
                                hi,
                                lo,
                                hi,
                                profile[9],
                                profile[10],
                                profile[11],
                            ])?;
                        }
                        ensure!(
                            get(208 + stage, 1)?[5..9] == [lo, hi, lo, hi],
                            "DPI readback mismatch"
                        );
                        Ok(())
                    }
                    _ => bail!("Unsupported command"),
                }
            }
        }?;
        Ok("Applied to SABRE".into())
    }
}
fn pulsar(f: &File, vgn: bool, a: Action) -> Result<String> {
    let exchange = |cmd: u8, addr: u8, n: u8, data: &[u8]| -> Result<Vec<u8>> {
        let mut b = [0u8; 17];
        b[..6].copy_from_slice(&[8, cmd, 0, 0, addr, n]);
        b[6..6 + data.len()].copy_from_slice(data);
        b[16] = b[..16].iter().fold(0x55u8, |x, y| x.wrapping_sub(*y));
        send(f, &b)?;
        let r = reply(f, |r| {
            r.len() == 17 && r[..2] == b[..2] && (!matches!(cmd, 7 | 8) || r[3..5] == b[3..5])
        })?;
        ensure!(r[2] == 0, "Pulsar rejected command");
        Ok(r[6..].to_vec())
    };
    let mut challenge = [0; 8];
    File::open("/dev/urandom")?.read_exact(&mut challenge[..4])?;
    let model = exchange(1, 0, 8, &challenge)?[6] as usize;
    let max = *([1000, 4000, 1000, 8000, 2000, 8000]
        .get(model)
        .context("Unknown receiver")?);
    let online = |on: bool| -> Result<()> {
        for _ in 0..20 {
            let r = exchange(3, 0, 0, &[on as u8])?;
            if r[4] != 1 {
                ensure!(!on || r[0] == 1, "Wake the mouse and retry");
                return Ok(());
            }
            sleep(Duration::from_millis(10))
        }
        bail!("Receiver busy")
    };
    online(true)?;
    let result = (|| -> Result<String> {
        let write = |addr, data: &[u8]| -> Result<()> {
            let n = data.len() as u8;
            exchange(7, addr, n, data)?;
            ensure!(
                &exchange(8, addr, n, &[])?[..data.len()] == data,
                "Readback failed"
            );
            Ok(())
        };
        let pair = |addr, v| write(addr, &[v, 0x55u8.wrapping_sub(v)]);
        match a {
            Action::Status => {
                return Ok(format!(
                    "Battery {}%   •   Up to {max} Hz",
                    exchange(4, 0, 0, &[])?[0]
                ));
            }
            Action::Dpi(d, _) => {
                ensure!(
                    d >= 50
                        && d % 50 == 0
                        && d <= if vgn { 26000 } else { 32000 }
                        && (d <= 30000 || d % 100 == 0)
                );
                let stage = exchange(8, 4, 1, &[])?[0];
                ensure!(stage < 8);
                let (raw, flag) = if vgn {
                    (d / 50 - 1, 0)
                } else if d >= 30100 {
                    ((d / 2 - 10050) / 50, 51)
                } else if d >= 10050 {
                    ((d - 10050) / 50, 34)
                } else {
                    (d / 10 - 1, 0)
                };
                let [lo, hi] = raw.to_le_bytes();
                let flags = flag | (hi << 2) | (hi << 6);
                write(
                    12 + 4 * stage,
                    &[
                        lo,
                        lo,
                        flags,
                        0x55u8.wrapping_sub(lo).wrapping_sub(lo).wrapping_sub(flags),
                    ],
                )?;
            }
            Action::Rate(h) => {
                ensure!(h <= max, "Maximum {max} Hz");
                pair(0, if h > 1000 { h / 125 } else { 1000 / h } as u8)?
            }
            Action::Lift(v) => pair(10, [3, 1, 2][v as usize])?,
            Action::Sleep(s) => {
                pair(173, (s / 10) as u8)?;
                pair(183, (s / 10) as u8)?
            }
            Action::Option(addr @ (169 | 171 | 175 | 177), v) => pair(addr, v)?,
            _ => bail!("Unsupported command"),
        }
        Ok("Mouse updated".into())
    })();
    let end = online(false);
    let msg = result?;
    end?;
    Ok(msg)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detected_models() {
        assert_eq!(
            models::lookup(0x1532, 0x0226).unwrap().1,
            Keyboard(2, 63, true)
        );
        assert_eq!(models::lookup(0x1b1c, 0x1b2f).unwrap().1, Sabre(10000));
        assert!(models::lookup(0x1532, 0x557).is_none());
    }
    #[test]
    fn feature_packet() {
        let p = razer_packet(63, 15, 4, &[1, 5, 255]);
        assert_eq!(&p[..12], &[0, 0, 63, 0, 0, 0, 3, 15, 4, 1, 5, 255]);
        assert_eq!(p[89], 3 ^ 15 ^ 4 ^ 1 ^ 5 ^ 255);
        assert_eq!(p[90], 0);
    }
}

#[cfg(test)]
mod hardware_tests {
    use super::*;

    #[test]
    #[ignore = "Briefly changes Huntsman Elite brightness and restores the original value"]
    fn huntsman_brightness() -> Result<()> {
        let d = scan()
            .into_iter()
            .find(|d| d.pid == 0x0226 && matches!(d.kind, Keyboard(..)))
            .context("Huntsman Elite missing")?;
        let Keyboard(_, tid, true) = d.kind else {
            bail!("Expected extended matrix")
        };
        let f = open(&d.path)?;
        let read = || -> Result<u8> { Ok(razer(&f, tid, 15, 132, &[1, 5, 0])?[11]) };
        let set = |value| razer(&f, tid, 15, 4, &[1, 5, value]);
        let original = read()?;
        let trial = if original >= 32 {
            original - 24
        } else {
            original + 24
        };
        let measured = set(trial).and_then(|_| {
            sleep(Duration::from_millis(150));
            read()
        });
        set(original)?;
        let restored = read()?;
        println!("Huntsman Elite: {original} -> {measured:?} -> {restored}");
        ensure!(restored == original, "Could not restore brightness");
        ensure!(measured? == trial, "Brightness write did not take effect");
        Ok(())
    }

    #[test]
    #[ignore = "Re-selects the currently active Corsair SABRE stage"]
    fn sabre_stage() -> Result<()> {
        let d = scan()
            .into_iter()
            .find(|d| d.pid == 0x1b2f && matches!(d.kind, Sabre(_)))
            .context("SABRE missing")?;
        let before = d.apply(Action::Status)?;
        let stage = before
            .split_whitespace()
            .nth(1)
            .context("Stage missing")?
            .parse()?;
        d.apply(Action::Stage(stage))?;
        let after = d.apply(Action::Status)?;
        println!("SABRE: {before} -> {after}");
        ensure!(before == after);
        Ok(())
    }
}

fn usb_name(vendor: &str, model: &str, fallback: &str) -> String {
    let vendor = vendor.trim();
    let model = model.trim();
    if model.is_empty() {
        fallback.to_owned()
    } else if vendor.is_empty() || model.to_lowercase().starts_with(&vendor.to_lowercase()) {
        model.to_owned()
    } else {
        format!("{vendor} {model}")
    }
}
#[derive(Clone, Debug)]
pub struct Stages {
    pub dpi: [u16; 6],
    pub mask: u8,
    pub current: usize,
    pub zones: [[u8; 3]; 4],
}
static SABRE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn sabre_write(f: &File, data: &[u8]) -> Result<()> {
    let mut b = [0; 65];
    b[1..=data.len()].copy_from_slice(data);
    send(f, &b)
}
fn sabre_read(f: &File, input: &File, slot: u8, store: u8) -> Result<Vec<u8>> {
    let req = [14, 19, slot, store];
    sabre_write(f, &req)?;
    reply(input, |r| r.len() >= 12 && r.starts_with(&req))
}
#[test]
fn product_names() {
    assert_eq!(
        usb_name("Razer", "Razer Huntsman Elite", "Keyboard"),
        "Razer Huntsman Elite"
    );
    assert_eq!(
        usb_name("Corsair", "SABRE RGB", "Mouse"),
        "Corsair SABRE RGB"
    );
    assert_eq!(usb_name("", "", "Device"), "Device");
}
impl Device {
    pub fn keyboard_id(&self) -> Option<String> {
        if matches!(self.kind, Sabre(_) | Mouse(..) | Pulsar(_)) {
            None
        } else {
            Some(format!("{:04x}:{:04x}", self.vendor, self.pid))
        }
    }
}
