use super::Card;
use crate::gpu::Registration;
use drm::{
    buffer::{self, DrmFourcc, DrmModifier, PlanarBuffer},
    control::{framebuffer, Device, FbCmd2Flags},
};
use gbm::BufferObject;
use std::os::fd::AsFd;
use std::{io, num::NonZeroU32};

/// A GBM front buffer stays locked from EGL swap through completion of the
/// *following* KMS flip. It cannot be reused while the display reads it.
pub(super) struct GbmFrame {
    pub framebuffer: framebuffer::Handle,
    _buffer: BufferObject<Registration>,
}

struct Planes {
    size: (u32, u32),
    handles: [Option<buffer::Handle>; 4],
    strides: [u32; 4],
    offsets: [u32; 4],
    modifier: Option<DrmModifier>,
}

impl PlanarBuffer for Planes {
    fn size(&self) -> (u32, u32) {
        self.size
    }
    fn format(&self) -> DrmFourcc {
        DrmFourcc::Xrgb8888
    }
    fn modifier(&self) -> Option<DrmModifier> {
        self.modifier
    }
    fn handles(&self) -> [Option<buffer::Handle>; 4] {
        self.handles
    }
    fn pitches(&self) -> [u32; 4] {
        self.strides
    }
    fn offsets(&self) -> [u32; 4] {
        self.offsets
    }
}

impl GbmFrame {
    pub fn new(card: &Card, mut bo: BufferObject<Registration>) -> io::Result<Self> {
        if let Some(registration) = bo.userdata() {
            return Ok(Self {
                framebuffer: registration.framebuffer,
                _buffer: bo,
            });
        }
        let count = bo.plane_count();
        if !(1..=4).contains(&count) || bo.format() != DrmFourcc::Xrgb8888 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "unexpected GBM framebuffer layout",
            ));
        }
        let mut layout = Planes {
            size: (bo.width(), bo.height()),
            handles: [None; 4],
            strides: [0; 4],
            offsets: [0; 4],
            modifier: match bo.modifier() {
                DrmModifier::Invalid | DrmModifier::Linear => None,
                modifier => Some(modifier),
            },
        };
        for i in 0..count as usize {
            // The Linux GBM backend uses the u32 GEM handle union member.
            // Device and card share the same open DRM file description.
            let handle = unsafe { bo.handle_for_plane(i as i32).u32_ };
            layout.handles[i] = Some(
                NonZeroU32::new(handle)
                    .ok_or_else(|| io::Error::other("invalid GBM handle"))?
                    .into(),
            );
            layout.strides[i] = bo.stride_for_plane(i as i32);
            layout.offsets[i] = bo.offset(i as i32);
        }
        let flags = if layout.modifier.is_some() {
            FbCmd2Flags::MODIFIERS
        } else {
            FbCmd2Flags::empty()
        };
        let fd = card.as_fd().try_clone_to_owned()?;
        let framebuffer = card.add_planar_framebuffer(&layout, flags)?;
        bo.set_userdata(Registration {
            card: fd,
            framebuffer,
        });
        Ok(Self {
            framebuffer,
            _buffer: bo,
        })
    }
}
