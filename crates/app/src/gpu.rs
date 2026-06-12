//! GPU presentation: uploads the tiny-skia frame to a texture and runs the CRT
//! post-process shader to the window surface.
//!
//! Targets `wgpu` 22 + `winit` 0.30. The frame texture is re-created when the scene
//! size changes; the surface is reconfigured on resize.

use crate::egui_overlay::EguiFrame;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use winit::window::Window;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    resolution: [f32; 2],
    time: f32,
    scanlines: f32,
    brightness: f32,
    quality: f32,
    padding: [f32; 2],
}

/// Owns the wgpu device/surface and the CRT pipeline.
pub struct Presenter {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    egui_renderer: Option<egui_wgpu::Renderer>,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    // Frame texture + bind group, recreated when the source size changes.
    frame: Option<FrameTexture>,
    // Set by the device-lost callback (driver reset, e.g. on fullscreen
    // transitions); present() then reports unhealthy so the app rebuilds the
    // presenter on a fresh device instead of submitting to a dead one.
    lost: Arc<AtomicBool>,
    scanlines: bool,
    brightness: f32,
    quality: f32,
}

struct FrameTexture {
    width: u32,
    height: u32,
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

impl Presenter {
    /// Creates a presenter for `window`. `scanlines` toggles the CRT scanline pass.
    pub fn new(window: Arc<Window>, scanlines: bool) -> anyhow::Result<Self> {
        pollster::block_on(Self::new_async(window, scanlines))
    }

    async fn new_async(window: Arc<Window>, scanlines: bool) -> anyhow::Result<Self> {
        let size = window.inner_size();
        // `Instance::default()` enumerates every backend, which loads the Vulkan
        // and OpenGL user-mode drivers of every installed GPU vendor and keeps
        // their private allocations resident for the process lifetime. Windows
        // requires DX12 only; `WGPU_BACKEND` still overrides for diagnostics.
        let backends = wgpu::util::backend_bits_from_env().unwrap_or(if cfg!(windows) {
            wgpu::Backends::DX12
        } else {
            wgpu::Backends::all()
        });
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            ..Default::default()
        });
        let surface = instance.create_surface(window.clone())?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            })
            .await
            .ok_or_else(|| anyhow::anyhow!("no suitable GPU adapter"))?;

        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("ampy-device"),
                    required_features: wgpu::Features::empty(),
                    // Use the adapter's real limits so large/high-DPI surfaces
                    // (e.g. 4K monitors) don't exceed the downlevel 2048 cap.
                    required_limits: adapter.limits(),
                    memory_hints: wgpu::MemoryHints::MemoryUsage,
                },
                None,
            )
            .await?;

        // Release builds abort on panic, and wgpu's default uncaptured-error
        // handler panics — which turned driver device resets (Intel commonly
        // does one when leaving fullscreen) into a hard crash. Log instead;
        // the device-lost callback below routes recovery.
        device.on_uncaptured_error(Box::new(|error| {
            log::error!("wgpu: {error}");
        }));
        let lost = Arc::new(AtomicBool::new(false));
        device.set_device_lost_callback({
            let lost = Arc::clone(&lost);
            Box::new(move |reason, message| {
                log::warn!("GPU device lost ({reason:?}): {message}; presenter will rebuild");
                lost.store(true, Ordering::Relaxed);
            })
        });

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(wgpu::TextureFormat::is_srgb)
            .unwrap_or(caps.formats[0]);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            // The dashboard renders one-second sensor data; a single queued frame
            // keeps the swapchain at its minimum allocation.
            desired_maximum_frame_latency: 1,
        };
        surface.configure(&device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("crt-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("crt.wgsl").into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("crt-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("crt-pl"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("crt-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: "vs_main",
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: "fs_main",
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("crt-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("crt-uniform"),
            size: std::mem::size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Ok(Self {
            surface,
            device,
            queue,
            config,
            pipeline,
            egui_renderer: None,
            bind_group_layout,
            sampler,
            uniform,
            frame: None,
            lost,
            scanlines,
            brightness: 1.0,
            quality: 1.0,
        })
    }

    pub fn set_scanlines(&mut self, enabled: bool) {
        self.scanlines = enabled;
    }

    pub fn set_brightness(&mut self, brightness: f32) {
        self.brightness = brightness.clamp(0.1, 1.0);
    }

    pub fn set_quality(&mut self, quality: f32) {
        self.quality = quality.clamp(0.0, 2.0);
    }

    /// Reconfigures the surface after a window resize.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
    }

    fn ensure_frame(&mut self, width: u32, height: u32) {
        let needs_new = self
            .frame
            .as_ref()
            .map_or(true, |f| f.width != width || f.height != height);
        if !needs_new {
            return;
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("frame-tex"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("crt-bg"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.uniform.as_entire_binding(),
                },
            ],
        });
        self.frame = Some(FrameTexture {
            width,
            height,
            texture,
            bind_group,
        });
    }

    /// Uploads the RGBA8 pixmap and presents it through the CRT shader.
    pub fn present(
        &mut self,
        rgba: &[u8],
        width: u32,
        height: u32,
        time: f32,
        mut egui_frame: Option<EguiFrame>,
    ) -> bool {
        if self.lost.load(Ordering::Relaxed) {
            return false;
        }
        self.ensure_frame(width, height);
        let Some(frame) = self.frame.as_ref() else {
            return false;
        };

        self.queue.write_texture(
            wgpu::ImageCopyTexture {
                texture: &frame.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        let params = Params {
            resolution: [width as f32, height as f32],
            time,
            scanlines: if self.scanlines { 1.0 } else { 0.0 },
            brightness: self.brightness,
            quality: self.quality,
            padding: [0.0; 2],
        };
        self.queue
            .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&params));

        let surface_tex = match self.surface.get_current_texture() {
            Ok(t) => t,
            Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                self.surface.configure(&self.device, &self.config);
                return true;
            }
            Err(wgpu::SurfaceError::OutOfMemory) => {
                log::error!("GPU surface out of memory; presenter recreation requested");
                return false;
            }
            Err(error) => {
                log::warn!("surface error: {error:?}");
                return true;
            }
        };
        let view = surface_tex
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("crt-encoder"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("crt-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &frame.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        if let Some(frame) = egui_frame.as_mut() {
            let renderer = self.egui_renderer.get_or_insert_with(|| {
                egui_wgpu::Renderer::new(&self.device, self.config.format, None, 1, false)
            });
            for (id, delta) in &frame.textures_delta.set {
                renderer.update_texture(&self.device, &self.queue, *id, delta);
            }
            renderer.update_buffers(
                &self.device,
                &self.queue,
                &mut encoder,
                &frame.paint_jobs,
                &frame.screen,
            );
            {
                let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("egui-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                renderer.render(
                    &mut pass.forget_lifetime(),
                    &frame.paint_jobs,
                    &frame.screen,
                );
            }
            for id in &frame.textures_delta.free {
                renderer.free_texture(id);
            }
        } else {
            self.egui_renderer = None;
        }
        self.queue.submit(Some(encoder.finish()));
        surface_tex.present();
        true
    }
}
