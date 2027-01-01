//! Linux DMA-BUF textures and native GPU completion fences.
//! Called only on the compositor thread with the owning EGL context current.
use super::{create_texture, Renderer};
use crate::{geometry::Size, Error};
use glow::{HasContext, NativeTexture};
use smithay::backend::allocator::{dmabuf::Dmabuf, Buffer, Format, Fourcc, Modifier};
use std::{
    ffi::c_void,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    ptr,
    rc::{Rc, Weak},
};

type Handle = *mut c_void;
type Query = unsafe extern "C" fn(Handle, i32, i32, *mut u64, *mut u32, *mut i32) -> u32;
type Create = unsafe extern "C" fn(Handle, Handle, u32, Handle, *const i32) -> Handle;
type Destroy = unsafe extern "C" fn(Handle, Handle) -> u32;
type Bind = unsafe extern "C" fn(u32, Handle);
type Fence = unsafe extern "C" fn(Handle, u32, *const i32) -> Handle;
type Dup = unsafe extern "C" fn(Handle, Handle) -> i32;

pub(crate) struct Importer {
    gl: Weak<glow::Context>,
    display: Handle,
    pub formats: Vec<Format>,
    create: Create,
    destroy: Destroy,
    bind: Bind,
    fence: Fence,
    dup: Dup,
    destroy_sync: Destroy,
}

pub(crate) struct Texture {
    gl: Weak<glow::Context>,
    pub name: NativeTexture,
    pub size: Size,
    pub buffer: Dmabuf,
}
impl Texture {
    pub fn has_alpha(&self) -> bool {
        matches!(
            self.buffer.format().code,
            Fourcc::Argb8888 | Fourcc::Abgr8888
        )
    }
}
impl Drop for Texture {
    fn drop(&mut self) {
        if let Some(gl) = self.gl.upgrade() {
            unsafe { gl.delete_texture(self.name) }
        }
    }
}
impl Importer {
    pub(super) fn new(renderer: &Renderer) -> Result<Self, Error> {
        let egl = &renderer.egl;
        for extension in [
            "EGL_EXT_image_dma_buf_import",
            "EGL_EXT_image_dma_buf_import_modifiers",
            "EGL_ANDROID_native_fence_sync",
            "EGL_KHR_image_base",
        ] {
            if !egl.supports(extension) {
                return Err(format!("missing {extension}").into());
            }
        }
        if !renderer
            .gl
            .supported_extensions()
            .contains("GL_OES_EGL_image")
        {
            return Err("missing GL_OES_EGL_image".into());
        }
        // Each pointer uses the extension ABI and is valid only while the
        // renderer owns its EGL library. The weak GL handle gates every call.
        macro_rules! load {
            ($symbol:literal,$ty:ty) => {{
                let p = egl.proc_address($symbol);
                if p.is_null() {
                    return Err("missing EGL extension entry point".into());
                }
                unsafe { std::mem::transmute::<*const c_void, $ty>(p) }
            }};
        }
        let display = egl.raw_display();
        let query = load!(c"eglQueryDmaBufModifiersEXT", Query);
        let mut formats = Vec::new();
        for code in [
            Fourcc::Xrgb8888,
            Fourcc::Argb8888,
            Fourcc::Xbgr8888,
            Fourcc::Abgr8888,
        ] {
            let mut modifiers = [0u64; 256];
            let mut external = [0u32; 256];
            let mut count = 0;
            if unsafe {
                query(
                    display,
                    code as i32,
                    256,
                    modifiers.as_mut_ptr(),
                    external.as_mut_ptr(),
                    &mut count,
                )
            } == 0
            {
                continue;
            }
            for (modifier, external_only) in
                modifiers.into_iter().zip(external).take(count as usize)
            {
                if external_only == 0 {
                    formats.push(Format {
                        code,
                        modifier: modifier.into(),
                    });
                }
            }
        }
        if formats.is_empty() {
            return Err("no EGL_TEXTURE_2D DMA-BUF layouts".into());
        }
        Ok(Self {
            gl: Rc::downgrade(&renderer.gl),
            display,
            formats,
            create: load!(c"eglCreateImageKHR", Create),
            destroy: load!(c"eglDestroyImageKHR", Destroy),
            bind: load!(c"glEGLImageTargetTexture2DOES", Bind),
            fence: load!(c"eglCreateSyncKHR", Fence),
            dup: load!(c"eglDupNativeFenceFDANDROID", Dup),
            destroy_sync: load!(c"eglDestroySyncKHR", Destroy),
        })
    }

    pub fn import(&self, buffer: Dmabuf, allow_implicit: bool) -> Result<Texture, Error> {
        let gl = self.gl.upgrade().ok_or("EGL context lost")?;
        let format = buffer.format();
        let implicit = format.modifier == Modifier::Invalid;
        let supported = if implicit {
            allow_implicit && self.formats.iter().any(|f| f.code == format.code)
        } else {
            self.formats.contains(&format)
        };
        if buffer.y_inverted()
            || !supported
            || !(1..=4).contains(&buffer.num_planes())
            || buffer.width() == 0
            || buffer.height() == 0
            || buffer.width() > 8192
            || buffer.height() > 8192
            || buffer.width() * buffer.height() > 4096 * 2160
        {
            return Err("unsupported DMA-BUF layout".into());
        }
        let mut attrs = vec![
            0x3057,
            buffer.width() as i32,
            0x3056,
            buffer.height() as i32,
            0x3271,
            format.code as i32,
        ];
        let modifier = u64::from(format.modifier);
        for (i, ((fd, offset), stride)) in buffer
            .handles()
            .zip(buffer.offsets())
            .zip(buffer.strides())
            .enumerate()
        {
            let plane = [0x3272, 0x3275, 0x3278, 0x3440][i];
            let lo = 0x3443 + i as i32 * 2;
            attrs.extend([
                plane,
                fd.as_raw_fd(),
                plane + 1,
                offset.try_into()?,
                plane + 2,
                stride.try_into()?,
            ]);
            if !implicit {
                attrs.extend([lo, modifier as i32, lo + 1, (modifier >> 32) as i32]);
            }
        }
        attrs.push(0x3038);
        unsafe {
            let name = create_texture(&gl, true)?;
            let image = (self.create)(
                self.display,
                ptr::null_mut(),
                0x3270,
                ptr::null_mut(),
                attrs.as_ptr(),
            );
            if image.is_null() {
                gl.delete_texture(name);
                return Err("EGL rejected DMA-BUF".into());
            }
            (self.bind)(glow::TEXTURE_2D, image);
            // The texture retains the image storage until deleted.
            (self.destroy)(self.display, image);
            if gl.get_error() != glow::NO_ERROR {
                gl.delete_texture(name);
                return Err("GL rejected DMA-BUF texture".into());
            }
            Ok(Texture {
                gl: self.gl.clone(),
                name,
                size: (buffer.width() as i32, buffer.height() as i32).into(),
                buffer,
            })
        }
    }

    pub fn completion(&self) -> Result<OwnedFd, Error> {
        let gl = self.gl.upgrade().ok_or("EGL context lost")?;
        unsafe {
            let sync = (self.fence)(self.display, 0x3144, ptr::null());
            if sync.is_null() {
                return Err("could not create completion fence".into());
            }
            gl.flush();
            let fd = (self.dup)(self.display, sync);
            (self.destroy_sync)(self.display, sync);
            if fd < 0 {
                return Err("could not export completion fence".into());
            }
            Ok(OwnedFd::from_raw_fd(fd))
        }
    }
}
