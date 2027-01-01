use super::devices::{Devices, Level};
use crate::media_keys::MediaKey;
use senin_gio::mpris::{Controller, Transport};
use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, SyncSender};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Operation {
    Set(u16),
    Step { up: bool, count: u16 },
    Toggle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Request {
    pub mic: bool,
    pub op: Operation,
    pub hud: bool,
}

impl Request {
    pub fn panel(mic: bool, op: Operation) -> Self {
        Self {
            mic,
            op,
            hud: false,
        }
    }

    fn key(key: MediaKey) -> Option<Self> {
        let (mic, op) = match key {
            MediaKey::Volume(up) => (false, Operation::Step { up, count: 1 }),
            MediaKey::Mute { mic } => (mic, Operation::Toggle),
            MediaKey::Playback(_) => return None,
        };
        Some(Self { mic, op, hud: true })
    }

    pub fn target(self, current: u16) -> Option<u16> {
        Some(
            match self.op {
                Operation::Set(percent) => percent,
                Operation::Step { up, count } => {
                    let step = count.saturating_mul(5);
                    if up {
                        current.saturating_add(step)
                    } else {
                        current.saturating_sub(step)
                    }
                }
                Operation::Toggle => return None,
            }
            .min(100),
        )
    }
}

// Keep only one volume write in flight. Network discovery and MPRIS calls
// must never hold a slider write until after a newer hardware-key command.
pub(super) struct Audio {
    send: SyncSender<Request>,
    replies: Receiver<(Request, Option<Level>)>,
    playback: SyncSender<Transport>,
    busy: bool,
    pending: VecDeque<Request>,
}

impl Audio {
    #[cfg(test)]
    pub fn mock() -> (
        Self,
        Receiver<Request>,
        mpsc::Sender<(Request, Option<Level>)>,
    ) {
        let (send, input) = mpsc::sync_channel(1);
        let (output, replies) = mpsc::channel();
        let (playback, _) = mpsc::sync_channel(1);
        (
            Self {
                send,
                replies,
                playback,
                busy: false,
                pending: VecDeque::new(),
            },
            input,
            output,
        )
    }

    pub fn start() -> Self {
        let (send, input) = mpsc::sync_channel(1);
        let (output, replies) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(request) = input.recv() {
                let result = Devices::write_audio(request);
                if output.send((request, result)).is_err() {
                    break;
                }
            }
        });
        let (playback, commands) = mpsc::sync_channel(32);
        std::thread::spawn(move || {
            let mut player = None;
            while let Ok(command) = commands.recv() {
                if player.is_none() {
                    player = Controller::connect();
                }
                if let Some(player) = &mut player {
                    player.send(command);
                }
            }
        });
        Self {
            send,
            replies,
            playback,
            busy: false,
            pending: VecDeque::new(),
        }
    }

    pub fn key(&mut self, key: MediaKey) {
        if let MediaKey::Playback(command) = key {
            let _ = self.playback.try_send(command);
        } else if let Some(request) = Request::key(key) {
            self.submit(request);
        }
    }

    pub fn submit(&mut self, request: Request) {
        if !self.busy {
            self.busy = self.send.try_send(request).is_ok();
            return;
        }
        // Coalesce only adjacent operations on the same endpoint. An
        // intervening mute or direction change must retain its position.
        if let Some(last) = self
            .pending
            .back_mut()
            .filter(|last| last.mic == request.mic && last.hud == request.hud)
        {
            match (&mut last.op, request.op) {
                (Operation::Set(v), Operation::Set(next)) => {
                    *v = next;
                    return;
                }
                (Operation::Step { up, count }, Operation::Step { up: next, count: n })
                    if *up == next =>
                {
                    *count = count.saturating_add(n);
                    return;
                }
                (Operation::Toggle, Operation::Toggle) => {
                    self.pending.pop_back();
                    return;
                }
                _ => {}
            }
        }
        // Bound latency even for a broken device generating alternating key events.
        if self.pending.len() < 32 {
            self.pending.push_back(request);
        }
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    pub fn poll(&mut self) -> Option<(Request, Option<Level>)> {
        let (request, mut result) = self.replies.try_recv().ok()?;
        if result.is_none() {
            // The default device may have disappeared. Do not replay old
            // levels against a newly connected headset.
            self.pending.retain(|next| next.mic != request.mic);
        }
        // Preserve the preview of later slider positions until their writes finish.
        if let Some(level) = &mut result {
            for next in self.pending.iter().filter(|next| next.mic == request.mic) {
                if let Some(percent) = next.target(level.volume) {
                    level.volume = percent;
                }
            }
        }
        self.busy = false;
        if let Some(next) = self.pending.pop_front() {
            self.submit(next);
        }
        Some((request, result))
    }
}
