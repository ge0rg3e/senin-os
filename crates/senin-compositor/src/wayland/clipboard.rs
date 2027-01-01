//! Bridge Senin clipboard requests to this seat, including in nested previews.
use super::{Desktop, PollFd, PollFlags, Protocol, Seat, Server};
use crate::{
    shell::history::{Clip, Item, PNG_LIMIT},
    state::{ClipboardRequest, PasteTarget},
};
use senin_display::MAX_CLIPBOARD_BYTES;
use smithay::wayland::selection::{
    data_device::{
        current_data_device_selection_userdata, request_data_device_client_selection,
        set_data_device_selection,
    },
    SelectionHandler, SelectionSource, SelectionTarget,
};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::OwnedFd,
        unix::{fs::FileTypeExt, net::UnixStream},
    },
    sync::Arc,
    time::{Duration, Instant},
};

const TEXT: [&str; 3] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];
const CHUNK: usize = 64 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct Clipboard {
    offered: Option<String>,
    selection_changed: bool,
    png: Option<String>,
    history_open: bool,
    decode: Option<std::thread::JoinHandle<Option<Item>>>,
    stale: bool,
    incoming: Option<Paste>,
    outgoing: Vec<SendClip>,
}

enum Destination {
    Field(PasteTarget),
    HistoryText,
    HistoryPng,
}

enum Received {
    Text(PasteTarget, String),
    HistoryText(String),
    HistoryPng(Vec<u8>),
}

struct Paste {
    stream: UnixStream,
    target: Destination,
    bytes: Vec<u8>,
    deadline: Instant,
}

struct SendClip {
    file: File,
    clip: Arc<Clip>,
    offset: usize,
    deadline: Instant,
}

impl SelectionHandler for Protocol {
    type SelectionUserData = Arc<Clip>;

    fn new_selection(
        &mut self,
        ty: SelectionTarget,
        source: Option<SelectionSource>,
        _: Seat<Self>,
    ) {
        if matches!(ty, SelectionTarget::Clipboard) {
            self.clipboard.reset();
            if let Some(source) = source {
                self.clipboard.selection_changed = true;
                let types = source.mime_types();
                self.clipboard.png = types
                    .iter()
                    .find(|t| t.eq_ignore_ascii_case("image/png"))
                    .cloned();
                self.clipboard.offered = TEXT
                    .iter()
                    .find_map(|mime| types.iter().find(|t| t.eq_ignore_ascii_case(mime)).cloned());
            }
        }
    }

    fn send_selection(
        &mut self,
        ty: SelectionTarget,
        mime: String,
        fd: OwnedFd,
        _: Seat<Self>,
        clip: &Arc<Clip>,
    ) {
        if !matches!(ty, SelectionTarget::Clipboard) {
            return;
        }
        let supported = match clip.as_ref() {
            Clip::Text(_) => TEXT.contains(&mime.as_str()),
            Clip::Image(_) => mime == "image/png",
        };
        if supported {
            self.clipboard.send(fd, clip.clone());
        }
    }
}

impl Clipboard {
    pub(super) fn sending(&self, clip: &Arc<Clip>) -> bool {
        self.outgoing
            .iter()
            .any(|send| Arc::ptr_eq(&send.clip, clip))
    }

    pub(super) fn send(&mut self, fd: OwnedFd, clip: Arc<Clip>) {
        if self.outgoing.len() >= 8 {
            return;
        }
        let file = File::from(fd);
        // O_NONBLOCK doesn't prevent disk I/O on regular files.
        if file
            .metadata()
            .is_ok_and(|m| m.file_type().is_fifo() || m.file_type().is_socket())
            && rustix::io::ioctl_fionbio(&file, true).is_ok()
        {
            self.outgoing.push(SendClip {
                file,
                clip,
                offset: 0,
                deadline: Instant::now() + TIMEOUT,
            });
        }
    }
}

impl SendClip {
    fn advance(&mut self) -> bool {
        if Instant::now() >= self.deadline {
            return false;
        }
        let bytes = match self.clip.as_ref() {
            Clip::Text(t) => t.as_bytes(),
            Clip::Image(png) => png.as_slice(),
        };
        match self
            .file
            .write(&bytes[self.offset..bytes.len().min(self.offset + CHUNK)])
        {
            Ok(n) => {
                self.offset += n;
                n != 0 && self.offset < bytes.len()
            }
            Err(e) => retry(&e),
        }
    }
}

fn retry(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

impl Clipboard {
    fn reset(&mut self) {
        self.offered = None;
        self.png = None;
        self.incoming = None;
        self.stale = true;
        self.history_open = false;
    }

    fn finish_image(&mut self, desktop: &mut Desktop) {
        if self.decode.as_ref().is_some_and(|job| job.is_finished()) {
            let item = self.decode.take().unwrap().join().ok().flatten();
            if !self.stale && desktop.history_open() {
                if let (Some(shell), Some(item)) = (desktop.input_shell(), item) {
                    shell.history.record_image(item);
                    desktop.redraw = true;
                }
            }
        }
    }

    pub(super) fn poll_fds<'a>(&'a self, sources: &mut Vec<PollFd<'a>>) {
        if let Some(paste) = &self.incoming {
            sources.push(PollFd::new(&paste.stream, PollFlags::IN));
        }
        for transfer in &self.outgoing {
            sources.push(PollFd::new(&transfer.file, PollFlags::OUT));
        }
    }

    // One bounded read per loop. Deliver only complete transfers at EOF.
    fn advance(&mut self) -> Option<Received> {
        self.outgoing.retain_mut(SendClip::advance);
        let mut paste = self.incoming.take()?;
        if Instant::now() >= paste.deadline {
            return None;
        }
        let limit = match paste.target {
            Destination::HistoryPng => PNG_LIMIT,
            _ => MAX_CLIPBOARD_BYTES,
        };
        let mut buffer = [0; CHUNK];
        match paste.stream.read(&mut buffer) {
            Ok(0) if !paste.bytes.is_empty() => {
                return Some(match paste.target {
                    Destination::Field(target) => {
                        Received::Text(target, String::from_utf8(paste.bytes).ok()?)
                    }
                    Destination::HistoryText => {
                        Received::HistoryText(String::from_utf8(paste.bytes).ok()?)
                    }
                    Destination::HistoryPng => Received::HistoryPng(paste.bytes),
                });
            }
            Ok(0) => return None,
            Ok(n) if paste.bytes.len() + n <= limit => paste.bytes.extend_from_slice(&buffer[..n]),
            Err(e) if retry(&e) => (),
            _ => return None,
        }
        self.incoming = Some(paste);
        None
    }
}

impl Protocol {
    fn publish(&mut self, desktop: &mut Desktop, clip: Clip) {
        let types = match &clip {
            Clip::Text(_) => TEXT.map(String::from).to_vec(),
            Clip::Image(_) => vec!["image/png".into()],
        };
        self.clipboard.reset();
        desktop.record_clip(clip.clone());
        if let Clip::Image(png) = &clip {
            if let Err(error) = desktop.publish_image_file(png) {
                tracing::warn!(%error, "clipboard file unavailable");
            }
        }
        set_data_device_selection::<Self>(&self.handle, &self.seat, types, Arc::new(clip));
    }

    fn paste(&mut self, desktop: &mut Desktop, target: PasteTarget) {
        self.clipboard.incoming = None;
        if let Some(clip) = current_data_device_selection_userdata::<Self>(&self.seat) {
            if let Clip::Text(text) = clip.as_ref() {
                desktop.paste_text(target, text.clone());
            }
            return;
        }
        if let Some(mime) = self.clipboard.offered.clone() {
            self.receive(mime, Destination::Field(target));
        }
    }

    fn receive(&mut self, mime: String, target: Destination) {
        let Ok((stream, writer)) = UnixStream::pair() else {
            return;
        };
        if stream.set_nonblocking(true).is_ok()
            && request_data_device_client_selection::<Self>(&self.seat, mime, writer.into()).is_ok()
        {
            self.clipboard.incoming = Some(Paste {
                stream,
                target,
                bytes: Vec::new(),
                deadline: Instant::now() + TIMEOUT,
            });
        }
    }

    fn history(&mut self, desktop: &mut Desktop) {
        self.clipboard.finish_image(desktop);
        if !desktop.history_open() {
            self.clipboard.history_open = false;
            self.clipboard.stale = true;
            if self
                .clipboard
                .incoming
                .as_ref()
                .is_some_and(|p| !matches!(p.target, Destination::Field(_)))
            {
                self.clipboard.incoming = None;
            }
        } else if !self.clipboard.history_open && self.clipboard.incoming.is_none() {
            if let Some(mime) = self.clipboard.png.clone() {
                if self.clipboard.decode.is_some() {
                    return;
                }
                self.receive(mime, Destination::HistoryPng);
            } else if let Some(mime) = self.clipboard.offered.clone() {
                self.receive(mime, Destination::HistoryText);
            }
            self.clipboard.history_open = true;
        }
    }
}

impl Server {
    pub(crate) fn update_clipboard(
        &mut self,
        desktop: &mut Desktop,
        requests: Vec<ClipboardRequest>,
    ) {
        let protocol = &mut self.protocol;
        if std::mem::take(&mut protocol.clipboard.selection_changed) {
            senin_files::discard_file_selection(&desktop.socket);
        }
        for request in requests {
            match request {
                ClipboardRequest::Copy(text) => protocol.publish(desktop, Clip::Text(text)),
                ClipboardRequest::Image(png) => protocol.publish(desktop, Clip::Image(png)),
                ClipboardRequest::Paste(target) => protocol.paste(desktop, target),
            }
        }
        if let Some(clip) = desktop.take_clipboard_pick() {
            if let Clip::Text(text) = &clip {
                if let Some(id) = desktop.focused_client() {
                    desktop.paste_text(id, text.clone());
                }
            }
            protocol.publish(desktop, clip);
        }
        protocol.history(desktop);
        if let Some(result) = protocol.clipboard.advance() {
            match result {
                Received::HistoryPng(bytes) => {
                    protocol.clipboard.stale = false;
                    protocol.clipboard.decode = std::thread::Builder::new()
                        .name("clipboard-png".into())
                        .spawn(move || Item::external_png(bytes))
                        .ok();
                }
                Received::HistoryText(text) => {
                    if let Some(shell) = desktop.input_shell() {
                        shell.history.record(Clip::Text(text));
                        desktop.redraw = true;
                    }
                }
                Received::Text(target, text) => desktop.paste_text(target, text),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transfer() -> (Clipboard, UnixStream) {
        let (stream, writer) = UnixStream::pair().unwrap();
        stream.set_nonblocking(true).unwrap();
        let paste = Paste {
            stream,
            target: Destination::Field(PasteTarget::Launcher),
            bytes: Vec::new(),
            deadline: Instant::now() + TIMEOUT,
        };
        (
            Clipboard {
                incoming: Some(paste),
                ..Default::default()
            },
            writer,
        )
    }

    #[test]
    fn png_requires_decodable_pixels_within_budget() {
        let png = tiny_skia::Pixmap::new(37, 23)
            .unwrap()
            .encode_png()
            .unwrap();
        assert!(Item::external_png(png[..24].to_vec()).is_none());
        let mut large = png.clone();
        large[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(Item::external_png(large).is_none());
        assert!(Item::external_png(png).is_some());
    }

    #[test]
    fn replacement_cancels_pending_history_transfer() {
        let (mut clipboard, mut writer) = transfer();
        clipboard.incoming.as_mut().unwrap().target = Destination::HistoryPng;
        writer.write_all(b"old selection").unwrap();
        drop(writer);
        assert!(clipboard.advance().is_none());
        clipboard.reset();
        assert!(clipboard.advance().is_none());
        assert!(clipboard.stale);
    }

    #[test]
    fn stalled_source_yields_and_expires_without_pasting_partial_text() {
        let (mut clipboard, mut writer) = transfer();
        writer.write_all(b"partial").unwrap();
        assert!(clipboard.advance().is_none());
        assert!(clipboard.advance().is_none());
        clipboard.incoming.as_mut().unwrap().deadline = Instant::now();
        drop(writer);
        assert!(clipboard.advance().is_none());
        assert!(clipboard.incoming.is_none());
    }

    #[test]
    fn invalid_or_oversized_text_is_discarded() {
        for (size, byte) in [(0, 0xff), (MAX_CLIPBOARD_BYTES, b'x')] {
            let (mut clipboard, mut writer) = transfer();
            clipboard
                .incoming
                .as_mut()
                .unwrap()
                .bytes
                .resize(size, b'a');
            writer.write_all(&[byte]).unwrap();
            drop(writer);
            assert!(clipboard.advance().is_none());
            assert!(clipboard.advance().is_none());
            assert!(clipboard.incoming.is_none());
        }
    }

    #[test]
    fn large_transfer_survives_backpressure_and_split_utf8() {
        let (mut clipboard, writer) = transfer();
        writer.set_nonblocking(true).unwrap();
        let text = "a".repeat(CHUNK - 1) + "🚀" + &"b".repeat(MAX_CLIPBOARD_BYTES - CHUNK - 3);
        let mut send = SendClip {
            file: File::from(OwnedFd::from(writer)),
            clip: Arc::new(Clip::Text(text.clone())),
            offset: 0,
            deadline: Instant::now() + TIMEOUT,
        };
        assert!(send.advance());
        assert!(send.offset <= CHUNK);
        clipboard.outgoing.push(send);
        for _ in 0..128 {
            if let Some(Received::Text(PasteTarget::Launcher, result)) = clipboard.advance() {
                assert_eq!(result, text);
                assert!(clipboard.outgoing.is_empty());
                return;
            }
        }
        panic!("transfer did not finish");
    }
}

// A terminal child has no wl_surface and never receives wl_keyboard focus.
// Data control exposes the entire clipboard, so restrict these globals to
// foreground jobs of our terminal at connection time.
use smithay::reexports::wayland_server::{Client, DisplayHandle};
use smithay::wayland::selection::{ext_data_control as ext, wlr_data_control as wlr};

pub(super) struct Control {
    ext: ext::DataControlState,
    wlr: wlr::DataControlState,
}

impl Control {
    pub fn new(handle: &DisplayHandle) -> Self {
        let allowed = |c: &Client| c.get_data::<super::Connection>().is_some_and(|c| c.control);
        Self {
            ext: ext::DataControlState::new::<Protocol, _>(handle, None, allowed),
            wlr: wlr::DataControlState::new::<Protocol, _>(handle, None, allowed),
        }
    }
}

impl ext::DataControlHandler for Protocol {
    fn data_control_state(&self) -> &ext::DataControlState {
        &self.control.ext
    }
}
impl wlr::DataControlHandler for Protocol {
    fn data_control_state(&self) -> &wlr::DataControlState {
        &self.control.wlr
    }
}
smithay::delegate_ext_data_control!(Protocol);
smithay::delegate_data_control!(Protocol);

fn job(stat: &str) -> Option<(u32, u32)> {
    // comm can itself contain spaces and closing parentheses.
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(1);
    let parent = fields.next()?.parse().ok()?;
    let group: u32 = fields.next()?.parse().ok()?;
    let session = fields.next()?.parse().ok()?;
    let tty: i32 = fields.next()?.parse().ok()?;
    let foreground: u32 = fields.next()?.parse().ok()?;
    (tty != 0 && group == foreground).then_some((parent, session))
}

pub(super) fn terminal_peer(stream: &UnixStream) -> bool {
    fn check(stream: &UnixStream) -> Option<bool> {
        let peer = rustix::net::sockopt::socket_peercred(stream).ok()?;
        if peer.uid != rustix::process::getuid() {
            return None;
        }
        let stat = |pid| std::fs::read_to_string(format!("/proc/{pid}/stat")).ok();
        let (_, session) = job(&stat(peer.pid.as_raw_nonzero().get() as u32)?)?;
        // The session leader (usually a shell) may be in the background.
        let leader = stat(session)?;
        let parent: u32 = leader
            .rsplit_once(')')?
            .1
            .split_whitespace()
            .nth(1)?
            .parse()
            .ok()?;
        let terminal = std::fs::read_link(format!("/proc/{parent}/exe")).ok()?;
        Some(
            terminal
                == std::env::current_exe()
                    .ok()?
                    .with_file_name("senin-terminal"),
        )
    }
    check(stream).unwrap_or(false)
}

#[test]
fn clipboard_requires_a_foreground_job() {
    assert_eq!(job("12 (a ) b) S 9 10 8 34816 10 0"), Some((9, 8)));
    assert_eq!(job("12 (job) S 9 10 8 34816 11 0"), None);
    assert_eq!(job("12 (job) S 9 10 8 0 -1 0"), None);
}
