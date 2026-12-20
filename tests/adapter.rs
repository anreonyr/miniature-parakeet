#![cfg(feature = "wgpu-backend")]
use gpu::*;

type TestResult<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[test]
#[ignore = "requires graphics adapter"]
fn shader_failure_is_recoverable() -> TestResult<()> {
    let (d, mut q) = Device::open()?;
    assert!(matches!(
        d.create_shader("bad shader syntax"),
        Err(DeviceError::Backend(_))
    ));
    let t = d.create_texture(TextureDesc {
        width: 3,
        height: 2,
        format: Format::Rgba8,
        usage: TextureUsage::Color,
    })?;
    assert_eq!(
        CommandBuffer::compile(
            &d,
            [Command::Render(RenderPass {
                color: (&t).into(),
                depth: None,
                clear: [1., 0., 0., 1.],
                draws: vec![Draw::Indexed(3)],
            })]
        )
        .err(),
        Some(CommandError::Pass(PassError::MissingPipeline))
    );
    let clear = CommandBuffer::compile(
        &d,
        [Command::Render(RenderPass {
            color: (&t).into(),
            depth: None,
            clear: [1., 0., 0., 1.],
            draws: vec![],
        })],
    )?;
    q.submit(clear)?.wait()?;
    assert_eq!(q.read_rgba(&t)?, [255, 0, 0, 255].repeat(6));
    Ok(())
}

#[test]
#[ignore = "requires graphics adapter"]
fn compact_rows() -> TestResult<()> {
    let (d, mut q) = Device::open()?;
    let t = d.create_texture(TextureDesc {
        width: 3,
        height: 2,
        format: Format::Rgba8,
        usage: TextureUsage::Sampled,
    })?;
    let b = d.create_buffer(BufferDesc {
        size: 24,
        usage: BufferUsage::Staging,
    })?;
    q.write_buffer(&b, 0, &[255; 24])?;
    let upload = CommandBuffer::compile(
        &d,
        [
            Command::CopyToTexture {
                src: b,
                offset: 0,
                dst: t.clone(),
                pitch: 12,
            },
            Command::Transition(t),
        ],
    )?;
    q.submit(upload)?.wait()?;
    Ok(q.drain()?)
}

#[test]
#[ignore = "requires graphics adapter"]
fn unused_vertex_binding_still_clears() -> TestResult<()> {
    let (d, mut q) = Device::open()?;
    let t = d.create_texture(TextureDesc {
        width: 4,
        height: 4,
        format: Format::Rgba8,
        usage: TextureUsage::Color,
    })?;
    let b = d.create_buffer(BufferDesc {
        size: 64,
        usage: BufferUsage::Vertex,
    })?;
    let clear = CommandBuffer::compile(
        &d,
        [Command::Render(RenderPass {
            color: (&t).into(),
            depth: None,
            clear: [0., 1., 0., 1.],
            draws: vec![Draw::Vertices(b)],
        })],
    )?;
    q.submit(clear)?.wait()?;
    assert_eq!(q.read_rgba(&t)?, [0, 255, 0, 255].repeat(16));
    Ok(())
}
