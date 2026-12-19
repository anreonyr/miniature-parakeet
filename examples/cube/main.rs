use glam::{Mat4, Vec3};
use gpu::*;
type AppResult<T> = std::result::Result<T, Box<dyn std::error::Error>>;
use std::{sync::Arc, time::Instant};
use winit::{
    event::{Event, WindowEvent},
    event_loop::EventLoop,
    window::WindowBuilder,
};
fn geometry() -> (Vec<[f32; 6]>, Vec<u16>) {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for (n, u, light) in [
        (Vec3::Z, Vec3::X, 1.),
        (-Vec3::Z, -Vec3::X, 0.85),
        (Vec3::X, -Vec3::Z, 0.62),
        (-Vec3::X, Vec3::Z, 0.7),
        (Vec3::Y, Vec3::X, 0.94),
        (-Vec3::Y, Vec3::X, 0.5),
    ] {
        let v = n.cross(u);
        let base = vertices.len() as u16;
        for (s, t) in [(0., 0.), (1., 0.), (1., 1.), (0., 1.)] {
            let p = n + u * (2. * s - 1.) + v * (2. * t - 1.);
            vertices.push([p.x, p.y, p.z, s, t, light]);
        }
        indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
    }
    (vertices, indices)
}

fn checker() -> Vec<u8> {
    (0..64 * 64)
        .flat_map(|i| {
            if (i % 64 / 8 + i / 512) % 2 == 0 {
                [34u8, 151, 154, 255]
            } else {
                [255, 222, 163, 255]
            }
        })
        .collect()
}

enum SlotState {
    Idle,
    InFlight(Completion),
}
struct FrameSlot<B: gpu::backend::Backend> {
    uniform: Buffer<B>,
    depth: Texture<B>,
    bindings: Bindings<B>,
    state: SlotState,
}
impl<B: gpu::backend::Backend> FrameSlot<B> {
    fn wait_ready(&mut self) -> Result<(), TimelineError> {
        if let SlotState::InFlight(done) = &self.state {
            done.wait()?;
            self.state = SlotState::Idle;
        }
        Ok(())
    }
    fn mark_in_flight(&mut self, done: Completion) {
        self.state = SlotState::InFlight(done);
    }
}
struct Cube<B: gpu::backend::Backend> {
    vertices: Buffer<B>,
    indices: Buffer<B>,
    pipeline: Pipeline<B>,
    slots: [FrameSlot<B>; 2],
    projection: Mat4,
}
impl<B: gpu::backend::Backend> Cube<B> {
    fn new(
        d: &Device<B>,
        q: &mut Queue<B>,
        width: u32,
        height: u32,
        format: Format,
    ) -> AppResult<Self> {
        let (v, i) = geometry();
        let pixels = checker();
        let vb: &[u8] = bytemuck::cast_slice(&v);
        let ib: &[u8] = bytemuck::cast_slice(&i);
        let buffer = |usage, size| d.create_buffer(BufferDesc { usage, size });
        let vertices = buffer(Usage::Vertex, vb.len() as u64)?;
        let indices = buffer(Usage::Index, ib.len() as u64)?;
        let texture = d.create_texture(TextureDesc {
            width: 64,
            height: 64,
            format: Format::Rgba8Srgb,
            usage: TextureUsage::Sampled,
        })?;
        let index_offset = vb.len() as u64;
        let pixel_offset = index_offset + ib.len() as u64;
        let staging = buffer(Usage::Staging, pixel_offset + pixels.len() as u64)?;
        let mut data = vec![0; pixel_offset as usize + pixels.len()];
        data[..vb.len()].copy_from_slice(vb);
        data[vb.len()..vb.len() + ib.len()].copy_from_slice(ib);
        data[pixel_offset as usize..].copy_from_slice(&pixels);
        write_buffer(q, &staging, 0, &data)?;
        let mut upload = CommandEncoder::new(d);
        upload.copy_buffer(&staging, 0, &vertices)?;
        upload.copy_buffer(&staging, index_offset, &indices)?;
        upload.copy_to_texture(&staging, pixel_offset, &texture, 256)?;
        upload.barrier(&vertices)?;
        upload.barrier(&indices)?;
        upload.transition(&texture)?;
        let commands = upload.finish()?;
        drop(staging);
        submit(q, commands)?.wait()?;
        q.collect()?;
        let shader = d.create_shader(include_str!("cube.wgsl"))?;
        let pipeline = d.create_pipeline(PipelineDesc {
            vertex: &shader,
            fragment: &shader,
            attributes: &[Attribute::Float3, Attribute::Float2, Attribute::Float],
            color: format,
            depth_test: true,
            layout: &[Slot::Uniform(64), Slot::Texture, Slot::Sampler],
        })?;
        let sampler = d.create_sampler()?;
        let make_slot = || -> AppResult<FrameSlot<B>> {
            let uniform = buffer(Usage::Uniform, 64)?;
            let depth = d.create_texture(TextureDesc {
                width,
                height,
                format: Format::Depth32,
                usage: TextureUsage::Depth,
            })?;
            let bindings = d.create_bindings(
                &pipeline,
                vec![
                    Binding::Uniform(uniform.clone()),
                    Binding::Texture(texture.clone()),
                    Binding::Sampler(sampler.clone()),
                ],
            )?;
            Ok(FrameSlot {
                uniform,
                depth,
                bindings,
                state: SlotState::Idle,
            })
        };
        let slots = [make_slot()?, make_slot()?];
        let projection = Mat4::perspective_rh(0.8, width as f32 / height as f32, 0.1, 100.)
            * Mat4::from_translation(Vec3::new(0., 0., -5.));
        Ok(Self {
            vertices,
            indices,
            pipeline,
            slots,
            projection,
        })
    }
    fn prepare_slot(&mut self, q: &mut Queue<B>, slot: usize, time: f32) -> AppResult<()> {
        let slot = &mut self.slots[slot];
        slot.wait_ready()?;
        let m = self.projection
            * Mat4::from_rotation_x(-0.42)
            * Mat4::from_rotation_y(time * 0.85 + 0.55);
        write_buffer(
            q,
            &slot.uniform,
            0,
            bytemuck::cast_slice(&m.to_cols_array()),
        )?;
        Ok(())
    }
    fn draw(&self, pass: &mut RenderPass<'_, B>, slot: usize) -> AppResult<()> {
        pass.bind_pipeline(&self.pipeline)?;
        pass.bind_resources(&self.slots[slot].bindings)?;
        pass.bind_vertex_buffer(&self.vertices)?;
        pass.bind_index_buffer(&self.indices)?;
        pass.draw_indexed(36)?;
        Ok(())
    }
}
fn main() -> AppResult<()> {
    let events = EventLoop::new()?;
    let window = Arc::new(
        WindowBuilder::new()
            .with_title("Textured cube")
            .with_resizable(false)
            .with_inner_size(winit::dpi::PhysicalSize::new(960, 640))
            .build(&events)?,
    );
    let size = window.inner_size();
    let (d, mut q, mut surface) = Device::window(window.clone(), size.width, size.height)?;
    let mut cube = Cube::new(&d, &mut q, size.width, size.height, surface.format())?;
    let mut slot = 0;
    let start = Instant::now();
    events.run(move |event, control| match event {
        Event::AboutToWait => window.request_redraw(),
        Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } => control.exit(),
        Event::WindowEvent {
            event: WindowEvent::RedrawRequested,
            ..
        } => {
            let mut draw = || -> AppResult<()> {
                let frame = surface.acquire()?;
                cube.prepare_slot(&mut q, slot, start.elapsed().as_secs_f32())?;
                let mut cmd = FrameEncoder::new(&d, frame);
                let mut pass = cmd.begin_render(FrameRenderDesc {
                    depth: Some(&cube.slots[slot].depth),
                    clear: [0.012, 0.021, 0.042, 1.],
                })?;
                cube.draw(&mut pass, slot)?;
                pass.end();
                cube.slots[slot].mark_in_flight(present(&mut q, &mut surface, cmd.finish()?)?);
                slot ^= 1;
                Ok(())
            };
            if let Err(e) = draw() {
                eprintln!("{e}");
                control.exit()
            }
        }
        Event::LoopExiting => {
            if let Err(e) = q
                .drain()
                .map_err(|e| -> Box<dyn std::error::Error> { e.into() })
                .and_then(|_| surface.close().map_err(Into::into))
            {
                eprintln!("{e}")
            }
        }
        _ => {}
    })?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn geometry_counts() {
        let (v, i) = geometry();
        assert_eq!((v.len(), i.len()), (24, 36));
        assert!(i.iter().all(|&x| x < 24));
    }
    #[test]
    #[ignore = "graphics adapter required"]
    fn three_frames() -> AppResult<()> {
        let (d, mut q) = Device::open()?;
        let format = Format::Rgba8Srgb;
        let mut cube = Cube::new(&d, &mut q, 65, 64, format)?;
        let mut targets = vec![];
        for i in 0..3 {
            let t = d.create_texture(TextureDesc {
                width: 65,
                height: 64,
                usage: TextureUsage::Color,
                format,
            })?;
            let slot = i % 2;
            cube.prepare_slot(&mut q, slot, i as f32 * 0.4)?;
            let mut cmd = CommandEncoder::new(&d);
            let mut pass = cmd.begin_render(RenderDesc {
                color: &t,
                depth: Some(&cube.slots[slot].depth),
                clear: [0.012, 0.021, 0.042, 1.],
            })?;
            cube.draw(&mut pass, slot)?;
            pass.end();
            cube.slots[slot].mark_in_flight(submit(&mut q, cmd.finish()?)?);
            targets.push(t);
        }
        drop(cube);
        let frames = targets
            .iter()
            .map(|t| read_rgba(&mut q, t))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for f in &frames {
            assert_eq!(f.len(), 65 * 64 * 4);
            assert_ne!(&f[..4], &f[8448..8452]);
        }
        assert_ne!(frames[0], frames[2]);
        assert_eq!(q.pending(), 0);
        Ok(())
    }
}
