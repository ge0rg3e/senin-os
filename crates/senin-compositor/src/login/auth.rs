use std::{
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::Duration,
};

use greetd_ipc::{codec::SyncCodec, AuthMessageType, ErrorType, Request, Response};
use zeroize::{Zeroize, Zeroizing};

pub(super) enum Command {
    Select(String),
    Submit(Zeroizing<String>),
}

pub(super) enum Status {
    Prompt { text: String, masked: bool },
    Ready,
    Denied,
    Unavailable,
    Started,
}

pub(super) struct Auth {
    pub commands: Sender<Command>,
    pub status: Receiver<Status>,
}

impl Auth {
    pub fn spawn(path: PathBuf) -> Self {
        let (commands, requests) = mpsc::channel();
        let (updates, status) = mpsc::channel();
        thread::spawn(move || {
            if let Err(error) = run(&path, requests, &updates) {
                tracing::warn!(%error, "could not communicate with greetd");
                let _ = updates.send(Status::Unavailable);
            }
        });
        Self { commands, status }
    }
}

fn run(
    path: &Path,
    requests: Receiver<Command>,
    updates: &Sender<Status>,
) -> Result<(), crate::Error> {
    let mut socket = UnixStream::connect(path)?;
    socket.set_read_timeout(Some(Duration::from_secs(30)))?;
    socket.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut active = false;
    let mut ready = false;

    for command in requests {
        let submitted = matches!(command, Command::Submit(_));
        let reply = match command {
            Command::Select(username) => {
                exchange(&mut socket, Request::CancelSession)?;
                exchange(&mut socket, Request::CreateSession { username })?
            }
            Command::Submit(_) if ready => Response::Success,
            Command::Submit(mut answer) if active => exchange(
                &mut socket,
                Request::PostAuthMessageResponse {
                    response: Some(std::mem::take(&mut *answer)),
                },
            )?,
            Command::Submit(_) => continue,
        };

        let status = match prompt(&mut socket, reply)? {
            Response::Success if submitted => {
                let (launcher, kind) = if std::env::var_os("SENIN_DIRECT_LOGIN").is_some() {
                    ("/usr/local/libexec/senin-wayland-session", "wayland")
                } else {
                    ("/usr/local/bin/senin-session", "x11")
                };
                let start = Request::StartSession {
                    cmd: vec![launcher.into(), "--login-transition".into()],
                    env: vec![
                        format!("XDG_SESSION_TYPE={kind}"),
                        "XDG_CURRENT_DESKTOP=Senin:GNOME".into(),
                    ],
                };
                if matches!(exchange(&mut socket, start)?, Response::Success) {
                    let _ = updates.send(Status::Started);
                    return Ok(());
                }
                active = false;
                ready = false;
                Status::Unavailable
            }
            Response::Success => {
                active = true;
                ready = true;
                Status::Ready
            }
            Response::AuthMessage {
                auth_message_type,
                auth_message,
            } => {
                active = true;
                ready = false;
                Status::Prompt {
                    text: auth_message,
                    masked: matches!(auth_message_type, AuthMessageType::Secret),
                }
            }
            Response::Error { error_type, .. } => {
                active = false;
                ready = false;
                match error_type {
                    ErrorType::AuthError => Status::Denied,
                    ErrorType::Error => Status::Unavailable,
                }
            }
        };
        if updates.send(status).is_err() {
            break;
        }
    }
    if active {
        let _ = exchange(&mut socket, Request::CancelSession);
    }
    Ok(())
}

fn prompt(socket: &mut UnixStream, mut reply: Response) -> Result<Response, crate::Error> {
    while matches!(
        reply,
        Response::AuthMessage {
            auth_message_type: AuthMessageType::Info | AuthMessageType::Error,
            ..
        }
    ) {
        reply = exchange(socket, Request::PostAuthMessageResponse { response: None })?;
    }
    Ok(reply)
}

fn exchange(socket: &mut UnixStream, mut request: Request) -> Result<Response, crate::Error> {
    let sent = request.write_to(socket);
    if let Request::PostAuthMessageResponse {
        response: Some(ref mut answer),
    } = request
    {
        answer.zeroize();
    }
    sent?;
    Ok(Response::read_from(socket)?)
}
