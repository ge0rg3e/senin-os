mod activation;
mod backend;
mod file_uris;
mod frame_trace;
mod geometry;
mod gpu;
use senin_gio as gio;
mod host;
mod icon_image;
mod latency;
mod login;
mod media_keys;
mod peer;
mod portal;
mod render;
mod shell;
mod state;
mod super_tap;
#[cfg(feature = "wayland-backend")]
mod wayland;
mod windows;

// Keep the Linux compositor runnable on Debian guests whose glibc predates the
// host's exported acosf symbol. Some graphics dependencies reference the C
// symbol even when their Rust implementation is otherwise self-contained.
#[no_mangle]
pub extern "C" fn acosf(value: f32) -> f32 {
    libm::acosf(value)
}

use std::{
    ffi::OsStr,
    io::{self, Write},
    os::unix::process::CommandExt,
    os::unix::{fs::MetadataExt, net::UnixListener},
    path::PathBuf,
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use senin_display::{launch::wayland_client as wayland_client_env, DISPLAY_ENV};

use crate::{render::Canvas, shell::Shell, state::Desktop};

pub(crate) type Error = Box<dyn std::error::Error>;

struct DisplaySocket {
    listener: UnixListener,
    path: PathBuf,
}

impl DisplaySocket {
    fn open() -> Result<Self, Error> {
        let runtime = PathBuf::from(
            std::env::var_os("XDG_RUNTIME_DIR")
                .ok_or("set XDG_RUNTIME_DIR to a private session directory")?,
        );
        let meta = runtime.metadata()?;
        if !runtime.is_absolute()
            || !meta.is_dir()
            || meta.uid() != rustix::process::geteuid().as_raw()
            || meta.mode() & 0o777 != 0o700
        {
            return Err("XDG_RUNTIME_DIR must be an absolute directory owned by the session user with mode 0700".into());
        }
        let path = runtime.join(format!("senin-{}.sock", std::process::id()));
        let listener = UnixListener::bind(&path)?;
        let socket = Self { listener, path };
        socket.listener.set_nonblocking(true)?;
        Ok(socket)
    }

    fn report_renderer(&self, name: &str) {
        if let Err(error) =
            std::fs::write(self.path.with_extension("renderer"), format!("{name}\n"))
        {
            tracing::debug!(%error, "could not write renderer status");
        }
    }
}

impl Drop for DisplaySocket {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(self.path.with_extension("renderer"));
        let _ = std::fs::remove_file(self.path.with_extension("stalls"));
        let _ = std::fs::remove_file(self.path.with_extension("modes"));
        let _ = std::fs::remove_file(self.path.with_extension("png"));
        senin_files::clear_clipboard(&self.path);
    }
}

// A helper left running after logout could affect the next graphical login.
fn session_child(command: &mut Command) {
    unsafe {
        command.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

pub(crate) fn native_client<'a>(command: &'a mut Command, socket: &OsStr) -> &'a mut Command {
    command.env_remove("SENIN_X11_DISPLAY");
    if std::env::var_os("SENIN_X11_APPS").is_some() {
        if let Some(display) = std::env::var_os("DISPLAY") {
            command.env("SENIN_X11_DISPLAY", display);
        }
    }
    session_child(command);
    command
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .env(
            "SENIN_DISPLAY_VERSION",
            senin_display::TERMINAL_TABS_VERSION.to_string(),
        )
        .env(DISPLAY_ENV, socket);
    if let Some(display) = shell::WAYLAND_DISPLAY.get() {
        wayland_client_env(command, display);
    }
    command
}

fn main() -> Result<(), Error> {
    // XSecureLock invokes these two installed helper names without desktop arguments.
    let executable = std::env::args_os().next().map(PathBuf::from);
    match executable
        .as_deref()
        .and_then(|path| path.file_name())
        .and_then(OsStr::to_str)
    {
        Some("auth_senin") => return login::unlock::run(true),
        Some("saver_senin") => return login::unlock::run(false),
        _ => {}
    }
    if let Ok(env_filter) = tracing_subscriber::EnvFilter::try_from_default_env() {
        tracing_subscriber::fmt()
            .with_env_filter(env_filter)
            .with_writer(io::stderr)
            .init();
    } else {
        tracing_subscriber::fmt().with_writer(io::stderr).init();
    }
    let mut args = std::env::args_os().skip(1).peekable();
    if args.next_if(|flag| flag == "--window-menu").is_some() {
        return host::window_menu::request();
    }
    if let Some(mode) = args.next_if(|flag| flag == "--open-folder" || flag == "--open-deb") {
        let path = PathBuf::from(args.next().ok_or("missing path")?);
        return portal::open_path(&path, mode == "--open-deb");
    }
    let headless = args.next_if(|f| f == "--headless").is_some();
    let preview = headless || args.next_if(|f| f == "--wayland").is_some();
    #[cfg(not(feature = "wayland-backend"))]
    if preview {
        return Err("preview requires the wayland-backend feature".into());
    }
    let dma = preview && args.next_if(|f| f == "--dmabuf").is_some();
    let direct = args.next_if(|flag| flag == "--drm").is_some();
    let session = args.next_if(|flag| flag == "--session").is_some();
    if (preview && session && !direct) || (headless && direct) {
        return Err("Wayland sessions require direct DRM and cannot use headless output".into());
    }
    let greeter = args.next_if(|flag| flag == "--greeter").is_some();
    let reveal = !greeter && args.next_if(|flag| flag == "--login-transition").is_some();
    let wallpaper = if args.next_if(|flag| flag == "--desktop").is_some() {
        Some(PathBuf::from(
            args.next_if(|arg| arg != "--").unwrap_or_else(|| {
                let path = PathBuf::from(senin_files::wallpaper::DEFAULT);
                if path.is_file() {
                    path.into_os_string()
                } else {
                    std::ffi::OsString::from("/usr/local/share/senin/wallpaper.png")
                }
            }),
        ))
    } else {
        None
    };
    let child = match args.next() {
        Some(flag) if flag == "--" => Some(args.next().ok_or("missing client program after --")?),
        None => None,
        _ => return Err(
            "usage: senin-compositor [--wayland [--dmabuf] [--drm]|--headless [--dmabuf]|--drm] [--session] [--greeter|--login-transition] [--desktop [WALLPAPER]] [-- PROGRAM [ARG ...]]"
                .into(),
        ),
    };
    if (greeter || reveal) && (!session || wallpaper.is_none() || child.is_some()) {
        return Err(
            "a login session requires --session and --desktop without a client command".into(),
        );
    }
    if (session || direct) && !greeter {
        std::env::set_var("SENIN_SESSION", "1");
    } else {
        std::env::remove_var("SENIN_SESSION");
    }
    if greeter && preview {
        return Err("the greeter must not accept Wayland clients".into());
    }
    if direct && session && !greeter && (!preview || wallpaper.is_none() || child.is_some() || dma)
    {
        return Err("direct sessions require --wayland --drm --session --desktop without a client or preview flags".into());
    }
    if direct || preview {
        std::env::remove_var("SENIN_X11_APPS");
    }
    let mut startup = session.then(|| {
        let (ready, receiver) = std::sync::mpsc::channel::<()>();
        thread::spawn(move || {
            if matches!(
                receiver.recv_timeout(Duration::from_secs(90)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ) {
                eprintln!("Senin timed out before presenting its first frame.");
                std::process::exit(124);
            }
        });
        ready
    });
    let mut welcome_sound = session && !greeter;
    let socket = DisplaySocket::open()?;
    #[cfg(not(feature = "wayland-backend"))]
    let mut host = backend::open(direct, session)?;
    #[cfg(feature = "wayland-backend")]
    // Declare the host before the server and desktop so all imported textures
    // are released while the owning EGL context is still current.
    let mut host: Box<dyn backend::Backend> = if headless {
        Box::new(backend::Headless::new(
            std::env::var("SENIN_HEADLESS_DRAG").ok().as_deref(),
            std::env::var_os("SENIN_RENDER_NODE"),
        )?)
    } else {
        backend::open(direct, session)?
    };
    #[cfg(feature = "wayland-backend")]
    let mut server = preview
        .then(|| wayland::Server::new(host.size(), host.refresh_hz()))
        .transpose()?;
    #[cfg(feature = "wayland-backend")]
    if direct && !greeter {
        if let Some(server) = &server {
            server.enable_relative_pointer();
        }
    }
    #[cfg(feature = "gbm-backend")]
    if session && direct && !greeter && host.uses_egl() {
        if let Err(error) = host.enable_dma(server.as_mut().unwrap()) {
            tracing::warn!(%error, "using shared memory for Wayland clients");
        }
    }
    if dma {
        #[cfg(feature = "gbm-backend")]
        host.enable_dma(server.as_mut().unwrap())?;
        #[cfg(not(feature = "gbm-backend"))]
        return Err("DMA-BUF preview requires gbm-backend".into());
    }
    #[cfg(feature = "wayland-backend")]
    if let Some(server) = &server {
        shell::WAYLAND_DISPLAY
            .set(server.name.clone())
            .map_err(|_| "duplicate Wayland display")?;
    }
    if direct && session && !greeter {
        let _ = shell::WAYLAND_SESSION.set(());
    }
    let depth_login = greeter && std::env::var_os("SENIN_SAFE_MODE").is_none();
    let mut shell = wallpaper
        .as_deref()
        .map(|path| {
            let session = session && !greeter;
            Shell::new(path, session).or_else(|e| {
                if path == std::path::Path::new(senin_files::wallpaper::DEFAULT) {
                    Shell::new(
                        std::path::Path::new("/usr/local/share/senin/wallpaper-session.jpg"),
                        session,
                    )
                } else {
                    Err(e)
                }
            })
        })
        .transpose()?;
    if direct && session && !greeter {
        if let Some(shell) = &mut shell {
            shell.direct_lock = true;
        }
    }
    let mut trace = frame_trace::Trace::from_env();
    if !direct
        && session
        && !greeter
        && !std::fs::read_to_string("/proc/cmdline")
            .is_ok_and(|args| args.split_ascii_whitespace().any(|arg| arg == "boot=live"))
    {
        if let (Some(shell), Some(path)) = (&mut shell, wallpaper.as_deref()) {
            shell.enable_lock(path);
        }
    }
    socket.report_renderer(host.renderer_name());
    let mut desktop = Desktop::new(socket.path.clone(), shell, host.size())?;
    // Bind both listeners and initialize the desktop before advertising
    // this session to applications started by D-Bus or the user manager.
    let _activation = shell::WAYLAND_DISPLAY
        .get()
        .filter(|_| {
            session && direct && !greeter && std::env::var_os("SENIN_LOGIN_ACTIVATION").is_some()
        })
        .map(|name| activation::Activation::publish(name));
    if session && !greeter && wallpaper.is_some() {
        desktop.share.output.reset(desktop.output);
        portal::start(
            socket.path.clone(),
            direct.then(|| desktop.listen_to_launches()),
            direct.then(|| desktop.share.output.clone()),
        );
    }
    if greeter {
        host.focus_greeter()?;
        let mut prompt = login::Greeter::new()?;
        if depth_login {
            if let Some(image) = desktop.wallpaper() {
                prompt.set_login_background(image);
            }
        }
        desktop.greeter = Some(prompt);
    }
    if reveal {
        desktop.reveal = Some(login::Reveal::new());
    }
    let mut scene = Canvas::new(Default::default());
    if !greeter {
        println!("{DISPLAY_ENV}={}", socket.path.display());
        #[cfg(feature = "wayland-backend")]
        if let Some(s) = &server {
            println!("WAYLAND_DISPLAY={}", s.name);
        }
        io::stdout().flush()?;
    }

    let child_exited = Arc::new(AtomicBool::new(false));
    if let Some(program) = child {
        let mut command = Command::new(program);
        native_client(command.args(args), socket.path.as_os_str());
        let mut child = command.spawn()?;
        let exited = Arc::clone(&child_exited);
        thread::spawn(move || {
            if let Err(error) = child.wait() {
                tracing::warn!(%error, "client wait failed");
            }
            exited.store(true, Ordering::Release);
        });
    }
    let mut latency = (direct && session && !greeter)
        .then(|| {
            latency::prepare();
            latency::Monitor::new(&socket.path)
        })
        .flatten();
    if let Some(monitor) = &latency {
        monitor.register();
    }
    let mut next_frame = Instant::now();
    while desktop.running
        && !((session || direct || preview) && child_exited.load(Ordering::Acquire))
    {
        if let Some(monitor) = &mut latency {
            monitor.begin();
        }
        let started = Instant::now();
        let host_drained = host.poll(&mut desktop, &mut || {
            #[cfg(feature = "wayland-backend")]
            if let Some(server) = &mut server {
                server.pause_input()?;
            }
            Ok(())
        })?;
        let input_done = Instant::now();
        crate::latency::mark("input");
        if !desktop.running {
            break;
        }
        desktop.refresh_hz = host.refresh_hz();
        #[cfg(feature = "wayland-backend")]
        if let Some(s) = &mut server {
            s.finish_presentation(host.as_mut());
            s.dispatch(
                &mut desktop,
                host.can_present() && Instant::now() >= next_frame,
            )
            .inspect_err(|error| {
                tracing::error!(%error, "Wayland dispatch failed");
            })?;
        }
        let clipboard = desktop.poll(&socket.listener)?;
        #[cfg(feature = "wayland-backend")]
        if let Some(s) = &mut server {
            s.update_file_drag(&mut desktop);
            s.flush_input()?;
            s.update_clipboard(&mut desktop, clipboard);
        } else {
            host.update_clipboard(&mut desktop, clipboard);
        }
        #[cfg(not(feature = "wayland-backend"))]
        host.update_clipboard(&mut desktop, clipboard);
        if !desktop.running {
            if greeter && (direct || std::env::var_os("SENIN_LOGIN_DISPLAY").is_some()) {
                if let Some(frame) = desktop.login_background() {
                    if let Err(error) = host.retain_login(&frame) {
                        tracing::warn!(%error, "could not retain sign-in background");
                    }
                }
            }
            break;
        }
        // Pointer shape can change without any damaged pixels, or because a
        // client changed its window state under a stationary pointer.
        host.update_cursor(&mut desktop)?;
        let frame_start = Instant::now();
        crate::latency::mark("clients");
        let paint = host.can_present() && desktop.needs_frame() && frame_start >= next_frame;
        #[cfg(feature = "wayland-backend")]
        let paint = paint && server.as_ref().is_none_or(|s| s.sampled);
        if paint {
            #[cfg(feature = "wayland-backend")]
            if let Some(s) = &mut server {
                desktop.traffic.feedback = s.begin_frame()?;
            }
            let damage = desktop.advance_shell(frame_start);
            crate::latency::mark("callbacks-shell");
            let used_egl = host.uses_egl();
            host.paint(&mut desktop, &mut scene, damage)?;
            if let Some(trace) = &mut trace {
                #[cfg(feature = "wayland-backend")]
                if let Some(s) = &server {
                    desktop.traffic.shm_bytes = s.collect_bytes();
                    desktop.traffic.popups = s.popup_count();
                }
                trace.record(
                    frame_start,
                    desktop.focused_bounds().unwrap_or_default(),
                    host.renderer_name(),
                    std::mem::take(&mut desktop.traffic),
                );
            }
            if welcome_sound {
                desktop.play_sound(shell::Sound::Welcome);
                welcome_sound = false;
            }
            if let Some(reveal) = &mut desktop.reveal {
                reveal.presented();
            }
            if let Some(ready) = startup.take() {
                let _ = ready.send(());
                if greeter {
                    // Optional, write-only QEMU channel. Never block sign-in on the host.
                    use std::os::unix::fs::OpenOptionsExt;
                    if let Ok(mut port) = std::fs::OpenOptions::new()
                        .write(true)
                        .custom_flags(libc::O_NONBLOCK)
                        .open("/dev/virtio-ports/org.senin.boot")
                    {
                        let _ = port.write_all(b"ready\n");
                    }
                }
                tracing::info!(
                    greeter,
                    renderer = host.renderer_name(),
                    "first frame presented"
                );
            }
            if used_egl && !host.uses_egl() {
                if dma {
                    return Err("lost EGL context during DMA-BUF preview".into());
                }
                socket.report_renderer(host.renderer_name());
            }
            let interval = host.frame_interval();
            // Keep the frame phase through small wake-up delays. After a stall,
            // start a new interval and avoid a burst of closely spaced frames.
            let phase = if frame_start.duration_since(next_frame) < interval / 2 {
                next_frame
            } else {
                frame_start
            };
            next_frame = phase + interval;
        }
        #[cfg(feature = "wayland-backend")]
        if let Some(s) = &mut server {
            if paint {
                s.finish_presentation(host.as_mut());
            }
            s.flush(paint).inspect_err(|error| {
                tracing::error!(%error, "Wayland flush failed");
            })?;
        }
        if let Some(monitor) = &mut latency {
            monitor.observe(started, input_done, frame_start, paint);
        }
        if host_drained {
            let mut timeout = if desktop
                .greeter
                .as_ref()
                .is_some_and(login::Greeter::waiting)
                || desktop.external_dock_blocked()
            {
                Duration::from_millis(16)
            } else {
                Duration::from_millis(100)
            };
            let ready = host.can_present();
            #[cfg(feature = "gbm-backend")]
            let ready = ready && !server.as_ref().is_some_and(|s| s.gpu_busy());
            if ready && desktop.needs_frame() {
                timeout = timeout.min(next_frame.saturating_duration_since(Instant::now()));
            } else if ready {
                timeout = timeout.min(desktop.share.wait());
            }
            #[cfg(feature = "wayland-backend")]
            if server.as_ref().is_some_and(|s| s.negotiating_drop()) {
                timeout = timeout.min(Duration::from_millis(16));
            }
            timeout = timeout.min(host.wait_timeout());
            let timeout = Timespec {
                tv_sec: timeout.as_secs() as _,
                tv_nsec: timeout.subsec_nanos().into(),
            };
            let mut sources = Vec::with_capacity(14);
            host.poll_fds(&mut sources);
            #[cfg(feature = "wayland-backend")]
            if let Some(s) = &server {
                s.poll_fds(&mut sources);
            }
            if !greeter {
                sources.push(PollFd::new(&socket.listener, PollFlags::IN));
            }
            sources.extend(desktop.client_fds());
            if let Err(error) = poll(&mut sources, Some(&timeout)) {
                if error != rustix::io::Errno::INTR {
                    return Err(error.into());
                }
            }
        }
    }
    Ok(())
}
