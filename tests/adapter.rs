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
    let mut e = CommandEncoder::new(&d);
    let mut pass = e.begin_render(RenderDesc {
        color: &t,
        depth: None,
        clear: [1., 0., 0., 1.],
    })?;
    assert_eq!(
        pass.draw_indexed(3),
        Err(CommandError::Pass(PassError::MissingPipeline))
    );
    pass.end();
    submit(&mut q, e.finish()?)?.wait()?;
    assert_eq!(read_rgba(&mut q, &t)?, [255, 0, 0, 255].repeat(6));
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
        usage: Usage::Staging,
    })?;
    write_buffer(&mut q, &b, 0, &[255; 24])?;
    let mut e = CommandEncoder::new(&d);
    e.copy_to_texture(&b, 0, &t, 12)?;
    e.transition(&t)?;
    submit(&mut q, e.finish()?)?.wait()?;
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
        usage: Usage::Vertex,
    })?;
    let mut e = CommandEncoder::new(&d);
    let mut pass = e.begin_render(RenderDesc {
        color: &t,
        depth: None,
        clear: [0., 1., 0., 1.],
    })?;
    pass.bind_vertex_buffer(&b)?;
    pass.end();
    drop(b);
    submit(&mut q, e.finish()?)?.wait()?;
    assert_eq!(read_rgba(&mut q, &t)?, [0, 255, 0, 255].repeat(16));
    Ok(())
}
