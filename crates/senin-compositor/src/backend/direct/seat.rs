use std::{
    cell::RefCell,
    collections::HashMap,
    fs::File,
    io,
    mem::MaybeUninit,
    os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd},
    path::Path,
    rc::Rc,
};

use input::LibinputInterface;
use libseat::{Device, Seat};

pub(super) type SharedSeat = Rc<RefCell<Seat>>;

pub(super) struct Console {
    tty: File,
    original: libc::termios,
}

impl Console {
    pub fn open() -> io::Result<Self> {
        let tty = File::open("/dev/tty")?;
        let fd = tty.as_raw_fd();
        let mut original = MaybeUninit::uninit();
        // The text console receives the same keyboard events as libinput. Keep
        // them from echoing or generating signals while Senin owns the session.
        let original = unsafe {
            if libc::tcgetattr(fd, original.as_mut_ptr()) == -1 {
                return Err(io::Error::last_os_error());
            }
            original.assume_init()
        };
        let mut graphical = original;
        graphical.c_lflag &= !(libc::ECHO | libc::ECHONL | libc::ISIG | libc::IEXTEN);
        graphical.c_iflag &= !libc::IXON;
        if unsafe { libc::tcsetattr(fd, libc::TCSAFLUSH, &graphical) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { tty, original })
    }

    pub fn activate(&self, vt: i32) -> bool {
        const VT_ACTIVATE: libc::c_ulong = 0x5606;
        // The ioctl takes an integer VT number. Linux checks ownership of this tty.
        unsafe {
            libc::ioctl(
                self.tty.as_raw_fd(),
                VT_ACTIVATE,
                libc::c_ulong::from(vt as u32),
            ) == 0
        }
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        // Flush keystrokes intended for the compositor before returning to the shell.
        unsafe { libc::tcsetattr(self.tty.as_raw_fd(), libc::TCSAFLUSH, &self.original) };
    }
}

pub(super) struct OpenedDevice {
    seat: SharedSeat,
    device: Option<Device>,
    fd: OwnedFd,
}

impl OpenedDevice {
    pub fn open(seat: &SharedSeat, path: &Path) -> io::Result<Self> {
        if path.to_str().is_none_or(|path| path.contains('\0')) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let device = seat
            .borrow_mut()
            .open_device(&path)
            .map_err(|error| io::Error::from_raw_os_error(error.0))?;
        // libseat tracks the device by ID. The caller owns the returned descriptor.
        let fd = unsafe { OwnedFd::from_raw_fd(device.as_fd().as_raw_fd()) };
        let opened = Self {
            seat: Rc::clone(seat),
            device: Some(device),
            fd,
        };
        rustix::io::fcntl_setfd(&opened, rustix::io::FdFlags::CLOEXEC)?;
        Ok(opened)
    }
}

impl AsFd for OpenedDevice {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

impl Drop for OpenedDevice {
    fn drop(&mut self) {
        if let Some(device) = self.device.take() {
            let _ = self.seat.borrow_mut().close_device(device);
        }
    }
}

pub(super) struct InputDevices {
    seat: SharedSeat,
    devices: HashMap<RawFd, OpenedDevice>,
}

impl InputDevices {
    pub fn new(seat: &SharedSeat) -> Self {
        Self {
            seat: Rc::clone(seat),
            devices: HashMap::new(),
        }
    }
}

impl LibinputInterface for InputDevices {
    fn open_restricted(&mut self, path: &Path, flags: i32) -> Result<OwnedFd, i32> {
        let errno = |error: io::Error| error.raw_os_error().unwrap_or(libc::EIO);
        let device = OpenedDevice::open(&self.seat, path).map_err(errno)?;
        let fd = device.as_fd().try_clone_to_owned().map_err(errno)?;
        // libinput asks for nonblocking reads. The duplicate shares status
        // flags with the descriptor received from the seat manager.
        let current = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
        if current == -1
            || unsafe {
                libc::fcntl(
                    fd.as_raw_fd(),
                    libc::F_SETFL,
                    current | (flags & libc::O_NONBLOCK),
                )
            } == -1
        {
            return Err(errno(io::Error::last_os_error()));
        }
        self.devices.insert(fd.as_raw_fd(), device);
        Ok(fd)
    }

    fn close_restricted(&mut self, fd: OwnedFd) {
        self.devices.remove(&fd.as_raw_fd());
    }
}
