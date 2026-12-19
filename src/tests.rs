use super::*;
use super::{Device as D, Queue as Q, Surface as S};
type Device = D<Validator>;
type Queue = Q<Validator>;
type Surface = S<Validator>;
use validation::{Validator, Window};
fn model() -> (Device, Queue, Rc<Validator>) {
    let b = Rc::new(Validator::default());
    let (d, q) = Device::pair(b.clone());
    (d, q, b)
}
fn buf(d: &Device, usage: Usage) -> Buffer<Validator> {
    d.create_buffer(BufferDesc { size: 64, usage }).unwrap()
}
fn tex(d: &Device, usage: TextureUsage) -> Texture<Validator> {
    d.create_texture(TextureDesc {
        width: 4,
        height: 4,
        format: if usage == TextureUsage::Depth {
            Format::Depth32
        } else {
            Format::Rgba8
        },
        usage,
    })
    .unwrap()
}
fn pipeline(d: &Device, l: &[Slot]) -> Pipeline<Validator> {
    let s = d.create_shader("stub").unwrap();
    d.create_pipeline(PipelineDesc {
        vertex: &s,
        fragment: &s,
        attributes: &[Attribute::Float3],
        color: Format::Rgba8,
        depth_test: false,
        layout: l,
    })
    .unwrap()
}
fn render<'a>(color: Target<'a, Validator>) -> RenderDesc<'a, Validator> {
    RenderDesc {
        color,
        depth: None,
        clear: [0.; 4],
    }
}
fn frame(d: &Device, s: &mut Surface) -> Result<CommandBuffer<Validator>> {
    let mut e = d.encoder();
    e.begin_render(render(Target::Frame(s.acquire()?)))?;
    e.end_render()?;
    e.finish()
}
fn window(d: &Device) -> (Surface, Rc<Window>) {
    let w = Rc::new(Window::default());
    (
        Surface::new(d.clone(), Box::new(w.clone()), Format::Rgba8, (4, 4)),
        w,
    )
}
#[test]
fn foreign_device() {
    let (d, mut q, _) = model();
    let (other, _, _) = model();
    assert!(matches!(
        q.submit(other.encoder().finish().unwrap()),
        Err(Error::ForeignDevice)
    ));
    assert!(matches!(
        q.write_buffer(&buf(&other, Usage::Uniform), 0, &[0; 64]),
        Err(Error::ForeignDevice)
    ));
    assert_eq!(
        d.encoder()
            .begin_render(render(Target::Texture(&tex(&other, TextureUsage::Color)))),
        Err(Error::ForeignDevice)
    );
}
#[test]
fn invalid_memory_and_range() {
    let (d, mut q, _) = model();
    assert!(d
        .create_buffer(BufferDesc {
            usage: Usage::Index,
            size: 63,
        })
        .is_err());
    let b = buf(&d, Usage::Uniform);
    assert!(q.write_buffer(&b, 4, &[0; 4]).is_err());
    q.write_buffer(&b, 0, &[0; 64]).unwrap();
    assert!(q.write_buffer(&b, u64::MAX, &[1; 4]).is_err());
    assert!(q.write_buffer(&b, 60, &[0; 4]).is_ok());
}
#[test]
fn layout_and_draw_validation() -> Result<()> {
    let (d, _, _) = model();
    let l = [Slot::Uniform(64)];
    let p = pipeline(&d, &l);
    assert!(d.create_bindings(&p, vec![]).is_err());
    assert!(d
        .create_bindings(&p, vec![Binding::Uniform(buf(&d, Usage::Index))])
        .is_err());
    assert!(d
        .create_bindings(
            &pipeline(&d, &[Slot::Uniform(80)]),
            vec![Binding::Uniform(buf(&d, Usage::Uniform))]
        )
        .is_err());
    let b = d.create_bindings(&p, vec![Binding::Uniform(buf(&d, Usage::Uniform))])?;
    let mut e = d.encoder();
    assert!(e.draw_indexed(3).is_err());
    e.begin_render(render(Target::Texture(&tex(&d, TextureUsage::Color))))?;
    assert_eq!(e.draw_indexed(3), Err(Error::Invalid("missing pipeline")));
    e.bind_pipeline(&pipeline(&d, &[]))?;
    assert!(e.bind_resources(&b).is_err());
    e.bind_pipeline(&pipeline(&d, &l))?;
    assert!(e.draw_indexed(3).is_err());
    e.bind_resources(&b)?;
    assert!(e.draw_indexed(3).is_err());
    e.bind_vertex_buffer(&buf(&d, Usage::Vertex))?;
    assert!(e.draw_indexed(3).is_err());
    e.bind_index_buffer(&buf(&d, Usage::Index))?;
    assert!(e.draw_indexed(33).is_err());
    e.draw_indexed(3)?;
    e.end_render()?;
    e.finish()?;
    Ok(())
}
#[test]
fn invalid_pass() -> Result<()> {
    let (d, _, _) = model();
    let mut e = d.encoder();
    let t = tex(&d, TextureUsage::Color);
    assert!(e.end_render().is_err());
    assert!(e
        .begin_render(RenderDesc {
            depth: Some(&t),
            ..render(Target::Texture(&t))
        })
        .is_err());
    e.begin_render(render(Target::Texture(&t)))?;
    assert!(e.finish().is_err());
    Ok(())
}
#[test]
fn transfer_protocol() -> Result<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, Usage::Staging);
    let v = buf(&d, Usage::Vertex);
    let t = tex(&d, TextureUsage::Sampled);
    let mut e = d.encoder();
    e.copy_buffer(&src, 0, &v)?;
    assert!(e.finish().is_err());
    let mut e = d.encoder();
    e.copy_buffer(&src, 0, &v)?;
    assert!(e
        .barrier(&v, Access::TransferWrite, Access::IndexRead)
        .is_err());
    e.barrier(&v, Access::TransferWrite, Access::VertexRead)?;
    e.copy_to_texture(&src, 0, &t, 16)?;
    e.transition(&t, Access::TransferWrite, Access::ShaderRead)?;
    assert!(q.submit(e.finish()?).is_err());
    assert_eq!(b.barriers.get(), 2);
    q.write_buffer(&src, 0, &[0; 64])?;
    let mut e = d.encoder();
    e.copy_buffer(&src, 0, &v)?;
    e.barrier(&v, Access::TransferWrite, Access::VertexRead)?;
    q.submit(e.finish()?)?;
    assert!(v.inner.initialized());
    Ok(())
}
#[test]
fn failed_submit_does_not_publish() -> Result<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, Usage::Staging);
    b.reject.set(true);
    assert!(q.write_buffer(&src, 0, &[0; 64]).is_err());
    assert!(!src.inner.initialized());
    assert_eq!(q.pending(), 0);
    Ok(())
}
#[test]
fn ownership_survives_wait_failure() -> Result<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, Usage::Staging);
    let weak = Rc::downgrade(&src.raw);
    drop(q.write_buffer(&src, 0, &[0; 64])?);
    drop(src);
    q.collect()?;
    assert!(weak.upgrade().is_some());
    b.wait_error.set(true);
    assert!(q.drain().is_err());
    assert_eq!(q.pending(), 1);
    b.wait_error.set(false);
    q.drain()?;
    assert!(weak.upgrade().is_none());
    Ok(())
}
#[test]
fn frame_abandon_and_close() -> Result<()> {
    let (d, mut q, mut s) = Device::validation();
    let c = frame(&d, &mut s)?;
    assert!(matches!(s.acquire(), Err(Error::Busy)));
    assert_eq!(s.close(), Err(Error::Busy));
    drop(c);
    drop(s.acquire()?);
    assert!(q.submit(frame(&d, &mut s)?).is_err());
    let c = frame(&d, &mut s)?;
    let done = q.submit_frame(c)?;
    assert!(!done.is_complete()?);
    done.wait()?;
    q.collect()?;
    assert_eq!(q.pending(), 0);
    s.close()?;
    s.close()?;
    assert!(matches!(s.acquire(), Err(Error::Closed)));
    Ok(())
}
#[test]
fn failure_before_and_after_acceptance() -> Result<()> {
    let (d, mut q, b) = model();
    let (mut s, w) = window(&d);
    b.reject.set(true);
    assert!(q.submit_frame(frame(&d, &mut s)?).is_err());
    assert_eq!(q.pending(), 0);
    assert_eq!(w.returned.get(), 1);
    b.reject.set(false);
    w.fail.set(true);
    assert!(matches!(
        q.submit_frame(frame(&d, &mut s)?),
        Err(Error::Presentation(_))
    ));
    assert_eq!(q.pending(), 1);
    q.drain()?;
    assert_eq!(w.returned.get(), 2);
    w.fail.set(false);
    q.submit_frame(frame(&d, &mut s)?)?.wait()?;
    assert_eq!(w.presented.get(), 1);
    assert_eq!(w.returned.get(), 3);
    Ok(())
}

#[test]
fn binding_without_draw_is_not_a_read() -> Result<()> {
    let (d, mut q, _) = model();
    let mut e = d.encoder();
    e.begin_render(render(Target::Texture(&tex(&d, TextureUsage::Color))))?;
    e.bind_vertex_buffer(&buf(&d, Usage::Vertex))?;
    e.bind_index_buffer(&buf(&d, Usage::Index))?;
    e.end_render()?;
    q.submit(e.finish()?)?.wait()
}
#[test]
fn waiting_later_retires_prefix() -> Result<()> {
    let (d, mut q, _) = model();
    let a = q.submit(d.encoder().finish()?)?;
    let b = q.submit(d.encoder().finish()?)?;
    b.wait()?;
    assert!(a.is_complete()?);
    q.collect()?;
    assert_eq!(q.pending(), 0);
    Ok(())
}
#[test]
fn failed_drop_retains_until_retry() -> Result<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, Usage::Uniform);
    let weak = Rc::downgrade(&src.raw);
    let done = q.write_buffer(&src, 0, &[1; 64])?;
    drop(src);
    b.wait_error.set(true);
    drop(q);
    assert!(!done.is_complete()?);
    assert!(weak.upgrade().is_some());
    b.wait_error.set(false);
    done.wait()?;
    assert!(weak.upgrade().is_none());
    Ok(())
}
#[test]
fn close_blocks_inflight_frame() -> Result<()> {
    let (d, mut q, mut s) = Device::validation();
    let done = q.submit_frame(frame(&d, &mut s)?)?;
    assert_eq!(s.close(), Err(Error::Busy));
    done.wait()?;
    s.close()
}
#[test]
fn last_observer_transfers_to_backend() -> Result<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, Usage::Uniform);
    let weak = Rc::downgrade(&src.raw);
    drop(q.write_buffer(&src, 0, &[0; 64])?);
    drop(src);
    b.wait_error.set(true);
    drop(q);
    assert_eq!(b.retired.get(), 1);
    assert!(weak.upgrade().is_none());
    Ok(())
}
#[test]
fn overwritten_bindings_and_access_plan() -> Result<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, Usage::Staging);
    let v = buf(&d, Usage::Vertex);
    let i = buf(&d, Usage::Index);
    let u = buf(&d, Usage::Uniform);
    let p = pipeline(&d, &[Slot::Uniform(16)]);
    let group = d.create_bindings(&p, vec![Binding::Uniform(u.clone())])?;
    let t = tex(&d, TextureUsage::Color);
    let mut e = d.encoder();
    e.begin_render(render(Target::Texture(&t)))?;
    e.bind_pipeline(&p)?;
    e.bind_resources(&d.create_bindings(&p, vec![Binding::Uniform(buf(&d, Usage::Uniform))])?)?;
    e.bind_vertex_buffer(&buf(&d, Usage::Vertex))?;
    e.bind_index_buffer(&buf(&d, Usage::Index))?;
    e.bind_resources(&group)?;
    e.bind_vertex_buffer(&v)?;
    e.bind_index_buffer(&i)?;
    e.draw_indexed(3)?;
    e.end_render()?;
    let draw = e.finish()?;
    q.write_buffer(&src, 0, &[0; 64])?;
    q.write_buffer(&u, 0, &[1; 64])?;
    let mut upload = d.encoder();
    upload.copy_buffer(&src, 0, &v)?;
    upload.copy_buffer(&src, 0, &i)?;
    upload.begin_render(render(Target::Texture(&tex(&d, TextureUsage::Color))))?;
    upload.end_render()?;
    upload.barrier(&v, Access::TransferWrite, Access::VertexRead)?;
    upload.barrier(&i, Access::TransferWrite, Access::IndexRead)?;
    q.submit(upload.finish()?)?;
    assert!(b.trace.borrow().iter().any(|x| x.id == src.id()
        && x.from == Access::TransferWrite
        && x.to == Access::TransferRead));
    q.submit(draw)?.wait()?;
    let plan = b.trace.borrow();
    assert_eq!(plan.len(), 4);
    assert!(plan
        .iter()
        .any(|x| x.id == u.id() && x.from == Access::TransferWrite && x.to == Access::UniformRead));
    Ok(())
}
#[test]
fn frame_transitions_and_rejection() -> Result<()> {
    let (d, mut q, b) = model();
    let (mut s, _) = window(&d);
    let done = q.submit_frame(frame(&d, &mut s)?)?;
    let plan = b.trace.borrow();
    assert_eq!(plan.len(), 2);
    assert_eq!(plan[0].from, Access::Acquired);
    assert_eq!(plan[0].to, Access::ColorWrite);
    assert_eq!(plan[1].from, Access::ColorWrite);
    assert_eq!(plan[1].to, Access::Present);
    done.wait()?;
    s.close()
}
#[test]
fn dropping_surface_retains_display_through_completion() -> Result<()> {
    let (d, mut q, _) = model();
    let (mut s, w) = window(&d);
    let weak = Rc::downgrade(&w);
    let c = q.submit_frame(frame(&d, &mut s)?)?;
    drop(w);
    drop(s);
    assert!(weak.upgrade().is_some());
    c.wait()?;
    assert!(weak.upgrade().is_none());
    Ok(())
}
#[test]
fn display_can_defer_close_after_gpu_completion() -> Result<()> {
    let (d, mut q, _) = model();
    let (mut s, w) = window(&d);
    q.submit_frame(frame(&d, &mut s)?)?.wait()?;
    w.display_busy.set(true);
    assert_eq!(s.close(), Err(Error::Busy));
    w.display_busy.set(false);
    s.close()?;
    assert!(matches!(s.acquire(), Err(Error::Closed)));
    Ok(())
}

#[test]
fn s0_upload_without_draw() -> Result<()> {
    let (d, mut q, _) = model();
    let src = buf(&d, Usage::Staging);
    let t = tex(&d, TextureUsage::Sampled);
    let mut e = d.encoder();
    e.copy_to_texture(&src, 0, &t, 16)?;
    e.transition(&t, Access::TransferWrite, Access::ShaderRead)?;
    let c = e.finish()?;
    assert!(!t.inner.initialized());
    assert_eq!(t.inner.last(), Access::Undefined);
    q.write_buffer(&src, 0, &[1; 64])?;
    let done = q.submit(c)?;
    assert!(!done.is_complete()?);
    assert!(t.inner.initialized());
    assert_eq!(t.inner.last(), Access::ShaderRead);
    assert_eq!(src.inner.last(), Access::TransferRead);
    done.wait()?;
    assert_eq!(q.pending(), 0);
    Ok(())
}

#[test]
fn s0_present_error() -> Result<()> {
    let (d, mut q, _) = model();
    let (mut s, w) = window(&d);
    let f = s.acquire()?;
    let r = f.parts().0.clone();
    let mut e = d.encoder();
    e.begin_render(render(Target::Frame(f)))?;
    e.end_render()?;
    w.fail.set(true);
    assert!(matches!(
        q.submit_frame(e.finish()?),
        Err(Error::Presentation(_))
    ));
    assert_eq!(w.presented.get(), 0);
    assert_eq!(q.pending(), 1);
    assert!(r.initialized());
    assert_eq!(r.last(), Access::Present);
    assert_eq!(s.close(), Err(Error::Busy));
    drop(s.acquire()?);
    assert_eq!(s.close(), Err(Error::Busy));
    q.drain()?;
    s.close()
}

#[test]
fn s0_same_texture_two_submissions() -> Result<()> {
    let (d, mut q, _) = model();
    let t = tex(&d, TextureUsage::Color);
    let weak = Rc::downgrade(&t.raw);
    let record = || -> Result<_> {
        let mut e = d.encoder();
        e.begin_render(render(Target::Texture(&t)))?;
        e.end_render()?;
        e.finish()
    };
    let a = q.submit(record()?)?;
    let b = q.submit(record()?)?;
    drop(t);
    assert_eq!(q.pending(), 2);
    a.wait()?;
    assert_eq!(q.pending(), 1);
    assert!(weak.upgrade().is_some());
    b.wait()?;
    assert!(weak.upgrade().is_none());
    Ok(())
}

#[test]
fn s0_display_busy_after_wait() -> Result<()> {
    let (d, mut q, _) = model();
    let (mut s, w) = window(&d);
    q.submit_frame(frame(&d, &mut s)?)?.wait()?;
    w.display_busy.set(true);
    assert_eq!(s.close(), Err(Error::Busy));
    drop(s.acquire()?);
    w.display_busy.set(false);
    s.close()
}

#[test]
fn two_encoders_share_identity_but_not_uploads() -> Result<()> {
    let (d, mut q, validator) = model();
    let src = buf(&d, Usage::Staging);
    q.write_buffer(&src, 0, &[1; 64])?;
    let t = tex(&d, TextureUsage::Sampled);
    let alias = t.clone();
    let other = tex(&d, TextureUsage::Sampled);
    let mut a = d.encoder();
    let mut b = d.encoder();
    a.copy_to_texture(&src, 0, &t, 16)?;
    assert!(a
        .transition(&other, Access::TransferWrite, Access::ShaderRead)
        .is_err());
    assert!(b
        .transition(&alias, Access::TransferWrite, Access::ShaderRead)
        .is_err());
    b.copy_to_texture(&src, 0, &alias, 16)?;
    b.transition(&t, Access::TransferWrite, Access::ShaderRead)?;
    q.submit(b.finish()?)?;
    assert_eq!(t.inner.last(), Access::ShaderRead);
    assert!(a.copy_to_texture(&src, 0, &alias, 16).is_err());
    a.transition(&alias, Access::TransferWrite, Access::ShaderRead)?;
    q.submit(a.finish()?)?;
    let accesses: Vec<_> = validator
        .trace
        .borrow()
        .iter()
        .filter(|dep| dep.id == t.id())
        .map(|dep| (dep.from, dep.to))
        .collect();
    assert_eq!(
        accesses,
        [
            (Access::ShaderRead, Access::TransferWrite),
            (Access::TransferWrite, Access::ShaderRead)
        ]
    );
    q.drain()
}

#[test]
fn readback_failure_keeps_published_state() -> Result<()> {
    let (d, mut q, _) = model();
    let color = tex(&d, TextureUsage::Color);
    let mut e = d.encoder();
    e.begin_render(render(Target::Texture(&color)))?;
    e.end_render()?;
    q.submit(e.finish()?)?;
    assert!(q.read_rgba(&color).is_err());
    assert_eq!(q.pending(), 0);
    assert_eq!(color.inner.last(), Access::ColorWrite);
    Ok(())
}
