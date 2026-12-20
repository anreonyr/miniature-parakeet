use glam::{Mat4, Vec3};
use gpu::{backend::Backend, *};
use std::{sync::Arc, time::Instant};
use winit::{
    event::{Event, WindowEvent},
    event_loop::EventLoop,
    window::WindowBuilder,
};

type AppResult<T> = Result<T, Box<dyn std::error::Error>>;

const WINDOW_SIZE: (u32, u32) = (960, 640);
const TEXTURE_SIZE: u32 = 64;
const TILE_SIZE: u32 = 8;
const UNIFORM_BYTES: u64 = 64;
const CLEAR_COLOR: [f64; 4] = [0.012, 0.021, 0.042, 1.0];

struct Mesh {
    vertices: Vec<[f32; 6]>, // [x, y, z, u, v, shade]
    indices: Vec<u16>,
}

fn cube_mesh() -> Mesh {
    let faces = [
        (Vec3::Z, Vec3::X, 1.0),
        (Vec3::NEG_Z, Vec3::NEG_X, 0.85),
        (Vec3::X, Vec3::NEG_Z, 0.62),
        (Vec3::NEG_X, Vec3::Z, 0.7),
        (Vec3::Y, Vec3::X, 0.94),
        (Vec3::NEG_Y, Vec3::X, 0.5),
    ];
    let (mut vertices, mut indices) = (Vec::with_capacity(24), Vec::with_capacity(36));
    for (normal, right, shade) in faces {
        let up = normal.cross(right);
        let base = vertices.len() as u16;
        for (u, v) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let p = normal + right * (2.0 * u - 1.0) + up * (2.0 * v - 1.0);
            vertices.push([p.x, p.y, p.z, u, v, shade]);
        }
        indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
    }
    Mesh { vertices, indices }
}

fn checker_rgba(size: u32, tile: u32) -> Vec<u8> {
    (0..size)
        .flat_map(|y| (0..size).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            if ((x / tile) + (y / tile)).is_multiple_of(2) {
                [34u8, 151, 154, 255]
            } else {
                [255, 222, 163, 255]
            }
        })
        .collect()
}

struct FrameSlot<B: Backend> {
    uniform: Buffer<B>,
    depth: Texture<B>,
    bindings: Bindings<B>,
    in_flight: Option<Completion>,
}

impl<B: Backend> FrameSlot<B> {
    fn new(
        device: &Device<B>,
        pipeline: &Pipeline<B>,
        texture: &Texture<B>,
        sampler: &Sampler<B>,
        size: (u32, u32),
    ) -> AppResult<Self> {
        let uniform = device.create_buffer(BufferDesc {
            usage: BufferUsage::Uniform,
            size: UNIFORM_BYTES,
        })?;
        let depth = device.create_texture(TextureDesc {
            width: size.0,
            height: size.1,
            format: Format::Depth32,
            usage: TextureUsage::Depth,
        })?;
        let bindings = device.create_bindings(
            pipeline,
            vec![
                Binding::Uniform(uniform.clone()),
                Binding::Texture(texture.clone()),
                Binding::Sampler(sampler.clone()),
            ],
        )?;
        Ok(Self {
            uniform,
            depth,
            bindings,
            in_flight: None,
        })
    }

    fn wait_and_write(&mut self, queue: &mut Queue<B>, transform: Mat4) -> AppResult<()> {
        if let Some(done) = self.in_flight.take() {
            done.wait()?;
        }
        let cols = transform.to_cols_array();
        queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&cols))?;
        Ok(())
    }
}

struct Cube<B: Backend> {
    vertices: Buffer<B>,
    indices: Buffer<B>,
    index_count: u32,
    pipeline: Pipeline<B>,
    slots: [FrameSlot<B>; 2],
    next_slot: usize,
    projection: Mat4,
}

impl<B: Backend> Cube<B> {
    fn new(
        device: &Device<B>,
        queue: &mut Queue<B>,
        size: (u32, u32),
        color_format: Format,
    ) -> AppResult<Self> {
        let mesh = cube_mesh();
        let vb: &[u8] = bytemuck::cast_slice(&mesh.vertices);
        let ib: &[u8] = bytemuck::cast_slice(&mesh.indices);
        let pixels = checker_rgba(TEXTURE_SIZE, TILE_SIZE);
        let index_offset = vb.len() as u64;
        let pixel_offset = index_offset + ib.len() as u64;
        let staged = [vb, ib, &pixels].concat();

        let vertices = device.create_buffer(BufferDesc {
            usage: BufferUsage::Vertex,
            size: vb.len() as u64,
        })?;
        let indices = device.create_buffer(BufferDesc {
            usage: BufferUsage::Index,
            size: ib.len() as u64,
        })?;
        let texture = device.create_texture(TextureDesc {
            width: TEXTURE_SIZE,
            height: TEXTURE_SIZE,
            format: Format::Rgba8Srgb,
            usage: TextureUsage::Sampled,
        })?;
        let staging = device.create_buffer(BufferDesc {
            usage: BufferUsage::Staging,
            size: staged.len() as u64,
        })?;
        queue.write_buffer(&staging, 0, &staged)?;

        let commands = CommandBuffer::compile(
            device,
            [
                Command::CopyBuffer {
                    src: staging.clone(),
                    offset: 0,
                    dst: vertices.clone(),
                },
                Command::CopyBuffer {
                    src: staging.clone(),
                    offset: index_offset,
                    dst: indices.clone(),
                },
                Command::CopyToTexture {
                    src: staging,
                    offset: pixel_offset,
                    dst: texture.clone(),
                    pitch: TEXTURE_SIZE * 4,
                },
                Command::Barrier(vertices.clone()),
                Command::Barrier(indices.clone()),
                Command::Transition(texture.clone()),
            ],
        )?;
        queue.submit(commands)?.wait()?;
        queue.collect()?;

        let shader = device.create_shader(include_str!("cube.wgsl"))?;
        let pipeline = device.create_pipeline(PipelineDesc {
            vertex: &shader,
            fragment: &shader,
            attributes: &[Attribute::Float3, Attribute::Float2, Attribute::Float],
            color: color_format,
            depth_test: true,
            layout: &[Slot::Uniform(UNIFORM_BYTES), Slot::Texture, Slot::Sampler],
        })?;
        let sampler = device.create_sampler()?;
        let slots = [
            FrameSlot::new(device, &pipeline, &texture, &sampler, size)?,
            FrameSlot::new(device, &pipeline, &texture, &sampler, size)?,
        ];
        let projection = Mat4::perspective_rh(0.8, size.0 as f32 / size.1 as f32, 0.1, 100.0)
            * Mat4::from_translation(Vec3::NEG_Z * 5.0);
        Ok(Self {
            vertices,
            indices,
            index_count: mesh.indices.len() as u32,
            pipeline,
            slots,
            next_slot: 0,
            projection,
        })
    }

    fn prepare_next_slot(&mut self, queue: &mut Queue<B>, elapsed: f32) -> AppResult<usize> {
        let slot = self.next_slot;
        let mvp = self.projection
            * Mat4::from_rotation_x(-0.42)
            * Mat4::from_rotation_y(elapsed * 0.85 + 0.55);
        self.slots[slot].wait_and_write(queue, mvp)?;
        self.next_slot ^= 1;
        Ok(slot)
    }

    fn scene<'s>(&self, color: ColorTarget<'s, B>, slot: usize) -> Command<'s, B> {
        Command::Render(RenderPass {
            color,
            depth: Some(self.slots[slot].depth.clone()),
            clear: CLEAR_COLOR,
            draws: vec![
                Draw::Pipeline(self.pipeline.clone()),
                Draw::Resources(self.slots[slot].bindings.clone()),
                Draw::Vertices(self.vertices.clone()),
                Draw::Indices(self.indices.clone()),
                Draw::Indexed(self.index_count),
            ],
        })
    }

    fn render_frame(
        &mut self,
        queue: &mut Queue<B>,
        presenter: &mut Presenter<B>,
        elapsed: f32,
    ) -> AppResult<()> {
        let frame = presenter.acquire()?;
        let slot = self.prepare_next_slot(queue, elapsed)?;
        let done = present(queue, presenter, frame, |color| {
            vec![self.scene(color, slot)]
        })?;
        self.slots[slot].in_flight = Some(done);
        Ok(())
    }

    #[cfg(test)]
    fn render_offscreen(
        &mut self,
        device: &Device<B>,
        queue: &mut Queue<B>,
        target: &Texture<B>,
        elapsed: f32,
    ) -> AppResult<()> {
        let slot = self.prepare_next_slot(queue, elapsed)?;
        let commands = CommandBuffer::compile(device, [self.scene(target.into(), slot)])?;
        self.slots[slot].in_flight = Some(queue.submit(commands)?);
        Ok(())
    }
}

fn main() -> AppResult<()> {
    let events = EventLoop::new()?;
    let window = Arc::new(
        WindowBuilder::new()
            .with_title("Textured cube")
            .with_resizable(false)
            .with_inner_size(winit::dpi::PhysicalSize::new(WINDOW_SIZE.0, WINDOW_SIZE.1))
            .build(&events)?,
    );
    let size = window.inner_size();
    let extent = (size.width, size.height);
    let (device, mut queue, mut presenter) = Device::window(window.clone(), extent.0, extent.1)?;
    let mut cube = Cube::new(&device, &mut queue, extent, presenter.format())?;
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
            if let Err(err) =
                cube.render_frame(&mut queue, &mut presenter, start.elapsed().as_secs_f32())
            {
                eprintln!("{err}");
                control.exit();
            }
        }
        Event::LoopExiting => {
            if let Err(err) = queue
                .drain()
                .map_err(Box::<dyn std::error::Error>::from)
                .and_then(|_| presenter.close().map_err(Into::into))
            {
                eprintln!("{err}");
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
        let mesh = cube_mesh();
        assert_eq!((mesh.vertices.len(), mesh.indices.len()), (24, 36));
        assert!(mesh.indices.iter().all(|&index| index < 24));
    }

    #[test]
    #[ignore = "graphics adapter required"]
    fn three_frames() -> AppResult<()> {
        let (device, mut queue) = Device::open()?;
        let format = Format::Rgba8Srgb;
        let extent = (65, 64);
        let mut cube = Cube::new(&device, &mut queue, extent, format)?;
        let mut targets = Vec::with_capacity(3);
        for index in 0..3 {
            let target = device.create_texture(TextureDesc {
                width: extent.0,
                height: extent.1,
                usage: TextureUsage::Color,
                format,
            })?;
            cube.render_offscreen(&device, &mut queue, &target, index as f32 * 0.4)?;
            targets.push(target);
        }
        drop(cube);
        let frames = targets
            .iter()
            .map(|target| queue.read_rgba(target))
            .collect::<Result<Vec<_>, _>>()?;
        for frame in &frames {
            assert_eq!(frame.len(), (extent.0 * extent.1 * 4) as usize);
            assert_ne!(&frame[..4], &frame[8448..8452]);
        }
        assert_ne!(frames[0], frames[2]);
        assert_eq!(queue.pending(), 0);
        Ok(())
    }
}
