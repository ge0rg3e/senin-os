use std::{
    ffi::{c_char, c_int, c_ulong, c_void, CStr},
    ptr,
};

use libloading::Library;

use crate::{
    geometry::{Rectangle, Size},
    Error,
};

type Handle = *mut c_void;
type Boolean = u32;

macro_rules! api {
    ($name:ident { $($symbol:ident($($arg:ty),*) -> $ret:ty),+ $(,)? }) => {
        #[allow(non_snake_case)]
        struct $name {
            $( $symbol: unsafe extern "C" fn($($arg),*) -> $ret, )+
            _library: Library,
        }

        impl $name {
            fn open(path: &str) -> Result<Self, Error> {
                // These signatures are the Xlib and EGL C ABI. Hold the library
                // for at least as long as its function pointers and handles.
                unsafe {
                    let library = Library::new(path)?;
                    Ok(Self {
                        $( $symbol: *library.get(concat!(stringify!($symbol), "\0").as_bytes())?, )+
                        _library: library,
                    })
                }
            }
        }
    };
}

api!(Xlib {
    XOpenDisplay(*const c_char) -> Handle,
    XCloseDisplay(Handle) -> c_int,
});

api!(Egl {
    eglGetDisplay(Handle) -> Handle,
    eglInitialize(Handle, *mut c_int, *mut c_int) -> Boolean,
    eglTerminate(Handle) -> Boolean,
    eglBindAPI(u32) -> Boolean,
    eglChooseConfig(Handle, *const c_int, *mut Handle, c_int, *mut c_int) -> Boolean,
    eglGetConfigAttrib(Handle, Handle, c_int, *mut c_int) -> Boolean,
    eglCreateContext(Handle, Handle, Handle, *const c_int) -> Handle,
    eglDestroyContext(Handle, Handle) -> Boolean,
    eglCreateWindowSurface(Handle, Handle, c_ulong, *const c_int) -> Handle,
    eglDestroySurface(Handle, Handle) -> Boolean,
    eglMakeCurrent(Handle, Handle, Handle, Handle) -> Boolean,
    eglQueryString(Handle, c_int) -> *const c_char,
    eglQuerySurface(Handle, Handle, c_int, *mut c_int) -> Boolean,
    eglSwapInterval(Handle, c_int) -> Boolean,
    eglSwapBuffers(Handle, Handle) -> Boolean,
    eglGetProcAddress(*const c_char) -> *const c_void,
    eglGetError() -> c_int,
});

const NONE: c_int = 0x3038;
const SURFACE_TYPE: c_int = 0x3033;
const WINDOW_BIT: c_int = 0x0004;
const RENDERABLE_TYPE: c_int = 0x3040;
const OPENGL_ES2_BIT: c_int = 0x0004;
const RED_SIZE: c_int = 0x3024;
const GREEN_SIZE: c_int = 0x3023;
const BLUE_SIZE: c_int = 0x3022;
const SAMPLE_BUFFERS: c_int = 0x3032;
const NATIVE_VISUAL_ID: c_int = 0x302e;
const OPENGL_ES_API: u32 = 0x30a0;
const CONTEXT_CLIENT_VERSION: c_int = 0x3098;
const CONTEXT_PRIORITY_LEVEL_IMG: c_int = 0x3100;
const CONTEXT_PRIORITY_HIGH_IMG: c_int = 0x3101;
const WIDTH: c_int = 0x3057;
const HEIGHT: c_int = 0x3056;

fn create_es2_context(
    high_priority: bool,
    mut create: impl FnMut(&[c_int]) -> Result<Handle, Error>,
) -> Result<Handle, Error> {
    // Keep the short composition pass responsive under GPU contention.
    // A driver can advertise the hint but deny it to an unprivileged client.
    if high_priority {
        match create(&[
            CONTEXT_CLIENT_VERSION,
            2,
            CONTEXT_PRIORITY_LEVEL_IMG,
            CONTEXT_PRIORITY_HIGH_IMG,
            NONE,
        ]) {
            Ok(context) => return Ok(context),
            Err(error) => tracing::debug!(%error, "retrying EGL at default priority"),
        }
    }
    create(&[CONTEXT_CLIENT_VERSION, 2, NONE])
}

type SwapDamage = unsafe extern "C" fn(Handle, Handle, *const c_int, c_int) -> Boolean;

pub(super) struct WindowContext {
    buffer_age: bool,
    swap_damage: Option<SwapDamage>,
    xlib: Option<Xlib>,
    api: Egl,
    xdisplay: Handle,
    display: Handle,
    context: Handle,
    surface: Handle,
    initialized: bool,
}

impl WindowContext {
    pub fn new(window: u32, visual: u32) -> Result<Self, Error> {
        let xlib = Xlib::open("libX11.so.6")?;
        let api = Egl::open("libEGL.so.1")?;
        // Xlib keeps this display connection alive independently of x11rb.
        let xdisplay = unsafe { (xlib.XOpenDisplay)(ptr::null()) };
        if xdisplay.is_null() {
            return Err("could not open the X11 display for EGL".into());
        }
        let mut egl = Self {
            xlib: Some(xlib),
            api,
            xdisplay,
            display: ptr::null_mut(),
            context: ptr::null_mut(),
            surface: ptr::null_mut(),
            initialized: false,
            buffer_age: false,
            swap_damage: None,
        };
        egl.display = unsafe { (egl.api.eglGetDisplay)(xdisplay) };
        egl.initialize(window.into(), visual)?;
        Ok(egl)
    }

    #[cfg(feature = "gbm-backend")]
    pub fn gbm(
        device: &gbm::Device<std::os::fd::OwnedFd>,
        surface: &gbm::Surface<super::Registration>,
    ) -> Result<Self, Error> {
        use gbm::AsRaw;
        let api = Egl::open("libEGL.so.1")?;
        // EGL_KHR_platform_gbm. Explicit platform selection keeps DISPLAY and
        // EGL_PLATFORM from silently routing this path to an X11 driver.
        type GetPlatform = unsafe extern "C" fn(u32, Handle, *const isize) -> Handle;
        let display = unsafe {
            let get = api
                ._library
                .get::<GetPlatform>(b"eglGetPlatformDisplay\0")?;
            get(0x31d7, device.as_raw_mut().cast(), ptr::null())
        };
        let mut egl = Self {
            xlib: None,
            xdisplay: ptr::null_mut(),
            api,
            display,
            context: ptr::null_mut(),
            surface: ptr::null_mut(),
            initialized: false,
            buffer_age: false,
            swap_damage: None,
        };
        egl.initialize(
            surface.as_raw_mut() as c_ulong,
            gbm::Format::Xrgb8888 as u32,
        )?;
        Ok(egl)
    }

    // Retain the EGL context and all client imports across output changes.
    #[cfg(feature = "gbm-backend")]
    pub fn replace_gbm(
        &mut self,
        surface: &gbm::Surface<super::Registration>,
        size: Size,
        commit: impl FnOnce() -> Result<(), Error>,
    ) -> Result<(), Error> {
        use gbm::AsRaw;
        let config = self.config(gbm::Format::Xrgb8888 as u32)?;
        let api = &self.api;
        unsafe {
            let new = (api.eglCreateWindowSurface)(
                self.display,
                config,
                surface.as_raw_mut() as c_ulong,
                ptr::null(),
            );
            self.check(!new.is_null(), "create resized EGL surface")?;
            if (api.eglMakeCurrent)(self.display, new, new, self.context) == 0 {
                (api.eglDestroySurface)(self.display, new);
                return Err("cannot bind resized EGL surface".into());
            }
            let old = std::mem::replace(&mut self.surface, new);
            (api.eglSwapInterval)(self.display, 0);
            let result = self.size().and_then(|actual| {
                if actual != size {
                    return Err("resized EGL output size mismatch".into());
                }
                commit()
            });
            if result.is_err() {
                self.surface = old;
                let restored = (api.eglMakeCurrent)(self.display, old, old, self.context);
                (api.eglDestroySurface)(self.display, new);
                self.check(restored != 0, "restore EGL surface")?;
            } else {
                (api.eglDestroySurface)(self.display, old);
            }
            result
        }
    }

    fn initialize(&mut self, window: c_ulong, visual: u32) -> Result<(), Error> {
        let api = &self.api;
        // All EGL calls run on the presentation thread. Attribute arrays end in EGL_NONE.
        unsafe {
            self.check(!self.display.is_null(), "eglGetDisplay")?;
            self.check(
                (api.eglInitialize)(self.display, ptr::null_mut(), ptr::null_mut()) != 0,
                "eglInitialize",
            )?;
            self.initialized = true;
            let mut high_priority = false;
            let extensions = (api.eglQueryString)(self.display, 0x3055); // EGL_EXTENSIONS
            if !extensions.is_null() {
                let extensions = CStr::from_ptr(extensions).to_string_lossy();
                let has = |name| extensions.split_ascii_whitespace().any(|e| e == name);
                high_priority = self.xlib.is_none() && has("EGL_IMG_context_priority");
                self.buffer_age = has("EGL_EXT_buffer_age") || has("EGL_KHR_partial_update");
                if has("EGL_KHR_swap_buffers_with_damage") {
                    let ptr = (api.eglGetProcAddress)(c"eglSwapBuffersWithDamageKHR".as_ptr());
                    if !ptr.is_null() {
                        self.swap_damage =
                            Some(std::mem::transmute::<*const c_void, SwapDamage>(ptr));
                    }
                }
            }
            self.check((api.eglBindAPI)(OPENGL_ES_API) != 0, "eglBindAPI")?;
            let config = self.config(visual)?;
            self.context = create_es2_context(high_priority, |attributes| {
                let context = (api.eglCreateContext)(
                    self.display,
                    config,
                    ptr::null_mut(),
                    attributes.as_ptr(),
                );
                self.check(!context.is_null(), "eglCreateContext")?;
                Ok(context)
            })?;
            self.surface = (api.eglCreateWindowSurface)(self.display, config, window, ptr::null());
            self.check(!self.surface.is_null(), "eglCreateWindowSurface")?;
            self.check(
                (api.eglMakeCurrent)(self.display, self.surface, self.surface, self.context) != 0,
                "eglMakeCurrent",
            )?;
            // Some nested displays do not allow controlling the swap interval.
            (api.eglSwapInterval)(self.display, i32::from(self.xlib.is_some()));
        }
        Ok(())
    }

    fn config(&self, visual: u32) -> Result<Handle, Error> {
        let api = &self.api;
        let attributes = [
            SURFACE_TYPE,
            WINDOW_BIT,
            RENDERABLE_TYPE,
            OPENGL_ES2_BIT,
            RED_SIZE,
            8,
            GREEN_SIZE,
            8,
            BLUE_SIZE,
            8,
            SAMPLE_BUFFERS,
            0,
            NONE,
        ];
        let mut count = 0;
        // First get the count, then look for the visual used to create the existing X11 window.
        unsafe {
            self.check(
                (api.eglChooseConfig)(
                    self.display,
                    attributes.as_ptr(),
                    ptr::null_mut(),
                    0,
                    &mut count,
                ) != 0,
                "eglChooseConfig",
            )?;
            let mut candidates = vec![ptr::null_mut(); count as usize];
            self.check(
                (api.eglChooseConfig)(
                    self.display,
                    attributes.as_ptr(),
                    candidates.as_mut_ptr(),
                    count,
                    &mut count,
                ) != 0,
                "eglChooseConfig",
            )?;
            for candidate in candidates.into_iter().take(count as usize) {
                let mut id = 0;
                if (api.eglGetConfigAttrib)(self.display, candidate, NATIVE_VISUAL_ID, &mut id) != 0
                    && id as u32 == visual
                {
                    return Ok(candidate);
                }
            }
        }
        Err("EGL has no OpenGL ES configuration for the native surface format".into())
    }

    #[cfg(feature = "gbm-backend")]
    pub(super) fn render_node(&self) -> Result<std::os::fd::OwnedFd, Error> {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        type QueryDisplay = unsafe extern "C" fn(Handle, c_int, *mut isize) -> u32;
        type QueryDevice = unsafe extern "C" fn(Handle, c_int) -> *const c_char;
        let display = self.proc_address(c"eglQueryDisplayAttribEXT");
        let device = self.proc_address(c"eglQueryDeviceStringEXT");
        if display.is_null() || device.is_null() {
            return Err("EGL device discovery unavailable".into());
        }
        // Select the render node corresponding to the actual EGL display,
        // including on hybrid systems where renderD128 may be the wrong GPU.
        unsafe {
            let query = std::mem::transmute::<*const c_void, QueryDisplay>(display);
            let name = std::mem::transmute::<*const c_void, QueryDevice>(device);
            let mut id = 0;
            if query(self.display, 0x322c, &mut id) == 0 || id == 0 {
                return Err("no EGL display device".into());
            }
            let path = name(id as Handle, 0x3377);
            if path.is_null() {
                return Err("EGL device has no DRM render node".into());
            }
            Ok(std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(OsStr::from_bytes(CStr::from_ptr(path).to_bytes()))?
                .into())
        }
    }

    #[cfg(feature = "gbm-backend")]
    pub(super) fn raw_display(&self) -> Handle {
        self.display
    }
    #[cfg(feature = "gbm-backend")]
    pub(super) fn supports(&self, extension: &str) -> bool {
        unsafe {
            let p = (self.api.eglQueryString)(self.display, 0x3055);
            !p.is_null()
                && CStr::from_ptr(p)
                    .to_string_lossy()
                    .split_ascii_whitespace()
                    .any(|e| e == extension)
        }
    }

    pub fn proc_address(&self, name: &CStr) -> *const c_void {
        unsafe { (self.api.eglGetProcAddress)(name.as_ptr()) }
    }

    pub fn size(&self) -> Result<Size, Error> {
        let (mut width, mut height) = (0, 0);
        let query = self.api.eglQuerySurface;
        unsafe {
            self.check(
                query(self.display, self.surface, WIDTH, &mut width) != 0,
                "eglQuerySurface",
            )?;
            self.check(
                query(self.display, self.surface, HEIGHT, &mut height) != 0,
                "eglQuerySurface",
            )?;
        }
        Ok((width, height).into())
    }

    pub fn buffer_age(&self) -> usize {
        let mut age = 0;
        if self.buffer_age
            && unsafe {
                (self.api.eglQuerySurface)(self.display, self.surface, 0x313D, &mut age)
                // EGL_BUFFER_AGE_EXT
            } != 0
        {
            age.max(0) as usize
        } else {
            0
        }
    }

    pub fn swap(&self, damage: Option<Rectangle>) -> Result<(), Error> {
        if let (Some(swap), Some(area)) = (self.swap_damage, damage) {
            let rect = [area.loc.x, area.loc.y, area.size.w, area.size.h];
            if unsafe { swap(self.display, self.surface, rect.as_ptr(), 1) } != 0 {
                return Ok(());
            }
        }
        self.check(
            unsafe { (self.api.eglSwapBuffers)(self.display, self.surface) != 0 },
            "eglSwapBuffers",
        )
    }

    fn check(&self, ok: bool, operation: &str) -> Result<(), Error> {
        if ok {
            return Ok(());
        }
        let code = unsafe { (self.api.eglGetError)() };
        Err(format!("{operation} failed with EGL error 0x{code:04x}").into())
    }
}

impl Drop for WindowContext {
    fn drop(&mut self) {
        let api = &self.api;
        let none = ptr::null_mut();
        unsafe {
            if self.initialized {
                if !self.context.is_null() {
                    (api.eglMakeCurrent)(self.display, none, none, none);
                    (api.eglDestroyContext)(self.display, self.context);
                }
                if !self.surface.is_null() {
                    (api.eglDestroySurface)(self.display, self.surface);
                }
                (api.eglTerminate)(self.display);
            }
            if let Some(xlib) = &self.xlib {
                (xlib.XCloseDisplay)(self.xdisplay);
            }
        }
    }
}

#[test]
fn context_priority_is_optional_and_retries_only_if_rejected() {
    let standard = [CONTEXT_CLIENT_VERSION, 2, NONE];
    let high = [
        CONTEXT_CLIENT_VERSION,
        2,
        CONTEXT_PRIORITY_LEVEL_IMG,
        CONTEXT_PRIORITY_HIGH_IMG,
        NONE,
    ];
    for (request, deny, expected) in [
        (false, false, vec![standard.as_slice()]),
        (true, false, vec![high.as_slice()]),
        (true, true, vec![high.as_slice(), standard.as_slice()]),
    ] {
        let mut attempts = Vec::new();
        let context = ptr::dangling_mut();
        let result = create_es2_context(request, |attrs| {
            attempts.push(attrs.to_vec());
            if deny && attrs == high {
                return Err("unsupported priority".into());
            }
            Ok(context)
        });
        assert_eq!(result.unwrap(), context);
        assert_eq!(attempts, expected);
    }
    assert!(create_es2_context(true, |_| Err("no context".into())).is_err());
}
