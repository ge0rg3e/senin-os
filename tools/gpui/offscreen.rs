// Linux Senin target for GPUI's Blade renderer.
use super::{BladeContext, BladeRenderer, create_path_intermediate_texture};
use blade_graphics as gpu;

pub(super) enum Target {
    Window(gpu::Surface),
    Senin(Offscreen),
}

pub(super) struct Offscreen {
    pub texture: gpu::Texture,
    pub view: gpu::TextureView,
    pub buffer: gpu::Buffer,
    len: usize,
}

impl Offscreen {
    fn new(gpu: &gpu::Context, size: gpu::Extent) -> Self {
        let (texture, view) = create_path_intermediate_texture(
            gpu,
            gpu::TextureFormat::Rgba8Unorm,
            size.width,
            size.height,
        );
        let len = size.width as usize * size.height as usize * 4;
        let buffer = gpu.create_buffer(gpu::BufferDesc {
            name: "Senin RGBA readback",
            size: len as u64,
            memory: gpu::Memory::Readback,
        });
        Self {
            texture,
            view,
            buffer,
            len,
        }
    }

    fn destroy(&self, gpu: &gpu::Context) {
        gpu.destroy_texture_view(self.view);
        gpu.destroy_texture(self.texture);
        gpu.destroy_buffer(self.buffer);
    }
}

impl Target {
    pub fn info(&self) -> gpu::SurfaceInfo {
        match self {
            Self::Window(s) => s.info(),
            Self::Senin(_) => gpu::SurfaceInfo {
                format: gpu::TextureFormat::Rgba8Unorm,
                alpha: gpu::AlphaMode::Ignored,
            },
        }
    }

    pub fn reconfigure(&mut self, gpu: &gpu::Context, config: gpu::SurfaceConfig) {
        match self {
            Self::Window(s) => gpu.reconfigure_surface(s, config),
            Self::Senin(s) => {
                s.destroy(gpu);
                *s = Offscreen::new(gpu, config.size);
            }
        }
    }

    pub fn destroy(&mut self, gpu: &gpu::Context) {
        match self {
            Self::Window(s) => gpu.destroy_surface(s),
            Self::Senin(s) => s.destroy(gpu),
        }
    }
}

impl BladeRenderer {
    pub(crate) fn new_senin(context: &BladeContext, size: gpu::Extent) -> anyhow::Result<Self> {
        let config = gpu::SurfaceConfig {
            size,
            usage: gpu::TextureUsage::TARGET | gpu::TextureUsage::COPY,
            display_sync: gpu::DisplaySync::Recent,
            color_space: gpu::ColorSpace::Srgb,
            allow_exclusive_full_screen: false,
            transparent: false,
        };
        Self::with_target(
            context,
            Target::Senin(Offscreen::new(&context.gpu, size)),
            config,
        )
    }

    pub(crate) fn pixels(&mut self) -> &[u8] {
        self.wait_for_gpu();
        let Target::Senin(s) = &self.surface else {
            unreachable!()
        };
        self.gpu.sync_buffer(s.buffer);
        let data = s.buffer.data();
        assert!(
            !data.is_null(),
            "Blade did not map the Senin readback buffer"
        );
        // SAFETY: Readback memory is mapped for the lifetime of the buffer. The
        // full copy has completed, and &mut self excludes resize, draw and destroy.
        unsafe { std::slice::from_raw_parts(data, s.len) }
    }
}
