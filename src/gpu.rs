use std::sync::Arc;
use winit::window::Window;

// Lección 5: aquí eliges el modo de presentar (tú lo escribes)
fn modo_present() -> wgpu::PresentMode {
    let modo = std::env::var("PRESENT").unwrap_or_default();
    match modo.as_str() {
        "immediate" => wgpu::PresentMode::Immediate,
        _ => wgpu::PresentMode::Fifo,
    }
}
// Un triángulo gigante que cubre toda la pantalla; el fragment lee el píxel de la textura.
// La textura es Bgra8Unorm: la GPU ya ordena los bytes B,G,R,0 como r,g,b,a. Solo ponemos alpha = 1.
const SHADER: &str = "
@group(0) @binding(0) var tex: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(textureLoad(tex, vec2<i32>(pos.xy), 0).rgb, 1.0);
}";

pub struct Gpu {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    texture: wgpu::Texture,
    bind: wgpu::BindGroup,
    pub buf: Vec<u32>, // el frame: un píxel = 0x00RRGGBB
    completo: bool, // true = la próxima vez subimos todo (textura nueva o frame perdido)

}

impl Gpu {
    pub fn new(window: Arc<Window>) -> Gpu {
        let size = window.inner_size();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance.create_surface(window).unwrap();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .unwrap();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();

        let caps = surface.get_capabilities(&adapter);
        eprintln!("present modes soportados: {:?}", caps.present_modes);
        let mut modo = modo_present();
        if !caps.present_modes.contains(&modo) {
            eprintln!("aviso: {modo:?} no está soportado, uso Fifo");
            modo = wgpu::PresentMode::Fifo;
        }
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: caps.formats[0].remove_srgb_suffix(),
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: modo,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            color_space: Default::default(),
            desired_maximum_frame_latency: 2, // cuántos frames se encolan (experimento para después)
        };
        surface.configure(&device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None, // wgpu deduce el layout del shader
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(config.format.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let (texture, bind) = Self::textura(&device, &pipeline, config.width, config.height);
        let buf = vec![0; (config.width * config.height) as usize];
        Gpu { surface, device, queue, config, pipeline, texture, bind, buf, completo: true }

    }

    fn textura(device: &wgpu::Device, pipeline: &wgpu::RenderPipeline, w: u32, h: u32) -> (wgpu::Texture, wgpu::BindGroup) {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm, // bytes B,G,R,0 = u32 0x00RRGGBB en little-endian
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())),
            }],
        });
        (texture, bind)
    }

    // Fuerza subir todo el frame en el próximo present (p. ej. cambió la fuente).
    pub fn invalidar(&mut self) {
        self.completo = true;
    }

    // Si cambió el tamaño de la ventana: reconfigura la surface y rehace textura y Vec.
    pub fn resize(&mut self, w: u32, h: u32) {
        if (w, h) == (self.config.width, self.config.height) {
            return;
        }
        self.config.width = w;
        self.config.height = h;
        self.surface.configure(&self.device, &self.config);
        (self.texture, self.bind) = Self::textura(&self.device, &self.pipeline, w, h);
        self.buf = vec![0; (w * h) as usize];
        self.completo = true; // textura nueva: hay que llenarla entera

    }

    // Sube `buf` a la textura y la dibuja en pantalla. Devuelve (acquire, gpu) en tiempo.
    pub fn present(&mut self, filas: std::ops::Range<usize>) -> Option<(std::time::Duration, std::time::Duration)> {
        let t = std::time::Instant::now();
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            // Lost / Outdated: reconfigurar y saltar este frame
            _ => {
                self.surface.configure(&self.device, &self.config);
                self.completo = true; // este frame no se subió: el próximo sube todo
                return None;
            }
        };
        let acquire = t.elapsed();

        let t = std::time::Instant::now();
        let (w, h) = (self.config.width, self.config.height);
        let filas = if self.completo { 0..h as usize } else { filas.start..filas.end.min(h as usize) };
        self.completo = false;
        if !filas.is_empty() {
            let mut destino = self.texture.as_image_copy();
            destino.origin.y = filas.start as u32; // empezamos a escribir en esa fila de la textura
            self.queue.write_texture(
                destino,
                bytemuck::cast_slice(&self.buf[filas.start * w as usize..filas.end * w as usize]),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * w), rows_per_image: None },
                wgpu::Extent3d { width: w, height: filas.len() as u32, depth_or_array_layers: 1 },
            );
        }
        let view = frame.texture.create_view(&Default::default());
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);
        self.queue.present(frame);
        Some((acquire, t.elapsed()))
    }
}
