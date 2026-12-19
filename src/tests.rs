use crate::{
    backend::DisplayError,
    command::{CommandBuffer, CommandError, PassError, RenderDesc, Target},
    device::{
        Attribute, Binding, Buffer, BufferDesc, Device as D, DeviceError, Format, Pipeline,
        PipelineDesc, Slot, Texture, TextureDesc, TextureUsage, Usage,
    },
    queue::{Queue as Q, QueueError},
    resource::{Access, RecordingError},
    surface::{LeaseError, Surface as S, SurfaceError},
    validation::{Validator, Window},
};
use std::rc::Rc;

type Device = D<Validator>;
type Queue = Q<Validator>;
type Surface = S<Validator>;
type TestResult<T> = Result<T, Box<dyn std::error::Error>>;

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

fn frame(d: &Device, s: &mut Surface) -> TestResult<CommandBuffer<Validator>> {
    let mut e = d.encoder();
    e.begin_render(render(Target::Frame(s.acquire()?)))?;
    e.end_render()?;
    Ok(e.finish()?)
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
        Err(QueueError::ForeignDevice)
    ));
    assert!(matches!(
        q.write_buffer(&buf(&other, Usage::Uniform), 0, &[0; 64]),
        Err(QueueError::Command(CommandError::ForeignDevice))
    ));
    assert_eq!(
        d.encoder()
            .begin_render(render(Target::Texture(&tex(&other, TextureUsage::Color)))),
        Err(CommandError::ForeignDevice)
    );
}

#[test]
fn invalid_memory_and_range() {
    let (d, mut q, _) = model();
    assert!(matches!(
        d.create_buffer(BufferDesc {
            usage: Usage::Index,
            size: 63,
        }),
        Err(DeviceError::InvalidBufferSize)
    ));
    let b = buf(&d, Usage::Uniform);
    assert_eq!(
        q.write_buffer(&b, 4, &[0; 4]).err(),
        Some(QueueError::Command(CommandError::UninitializedPartialWrite))
    );
    q.write_buffer(&b, 0, &[0; 64]).unwrap();
    assert_eq!(
        q.write_buffer(&b, u64::MAX, &[1; 4]).err(),
        Some(QueueError::Command(CommandError::InvalidWriteRange))
    );
    assert!(q.write_buffer(&b, 60, &[0; 4]).is_ok());
}

#[test]
fn layout_and_draw_validation() -> TestResult<()> {
    let (d, _, _) = model();
    let l = [Slot::Uniform(64)];
    let p = pipeline(&d, &l);
    assert!(matches!(
        d.create_bindings(&p, vec![]),
        Err(DeviceError::BindingCountMismatch)
    ));
    assert!(matches!(
        d.create_bindings(&p, vec![Binding::Uniform(buf(&d, Usage::Index))]),
        Err(DeviceError::InvalidUniformBinding)
    ));
    assert!(matches!(
        d.create_bindings(
            &pipeline(&d, &[Slot::Uniform(80)]),
            vec![Binding::Uniform(buf(&d, Usage::Uniform))]
        ),
        Err(DeviceError::InvalidUniformBinding)
    ));
    let b = d.create_bindings(&p, vec![Binding::Uniform(buf(&d, Usage::Uniform))])?;
    let mut e = d.encoder();
    assert_eq!(e.draw_indexed(3), Err(CommandError::OutsidePass));
    e.begin_render(render(Target::Texture(&tex(&d, TextureUsage::Color))))?;
    assert_eq!(
        e.draw_indexed(3),
        Err(CommandError::Pass(PassError::MissingPipeline))
    );
    e.bind_pipeline(&pipeline(&d, &[]))?;
    assert_eq!(
        e.bind_resources(&b),
        Err(CommandError::Pass(PassError::IncompatibleBindingLayout))
    );
    e.bind_pipeline(&pipeline(&d, &l))?;
    assert_eq!(
        e.draw_indexed(3),
        Err(CommandError::Pass(PassError::MissingBindings))
    );
    e.bind_resources(&b)?;
    assert_eq!(
        e.draw_indexed(3),
        Err(CommandError::Pass(PassError::VerticesTooShort))
    );
    e.bind_vertex_buffer(&buf(&d, Usage::Vertex))?;
    assert_eq!(
        e.draw_indexed(3),
        Err(CommandError::Pass(PassError::IndicesTooShort))
    );
    e.bind_index_buffer(&buf(&d, Usage::Index))?;
    assert_eq!(
        e.draw_indexed(33),
        Err(CommandError::Pass(PassError::IndicesTooShort))
    );
    e.draw_indexed(3)?;
    e.end_render()?;
    e.finish()?;
    Ok(())
}

#[test]
fn invalid_pass() -> TestResult<()> {
    let (d, _, _) = model();
    let mut e = d.encoder();
    let t = tex(&d, TextureUsage::Color);
    assert_eq!(e.end_render(), Err(CommandError::OutsidePass));
    assert_eq!(
        e.begin_render(RenderDesc {
            depth: Some(&t),
            ..render(Target::Texture(&t))
        }),
        Err(CommandError::InvalidDepthAttachment)
    );
    e.begin_render(render(Target::Texture(&t)))?;
    assert!(matches!(e.finish(), Err(CommandError::InsidePass)));
    Ok(())
}

#[test]
fn transfer_protocol() -> TestResult<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, Usage::Staging);
    let v = buf(&d, Usage::Vertex);
    let t = tex(&d, TextureUsage::Sampled);
    let mut e = d.encoder();
    e.copy_buffer(&src, 0, &v)?;
    assert!(matches!(
        e.finish(),
        Err(CommandError::Recording(RecordingError::UnfinishedUpload))
    ));
    let mut e = d.encoder();
    e.copy_buffer(&src, 0, &v)?;
    assert_eq!(
        e.transition(&t),
        Err(CommandError::Recording(RecordingError::NoPendingUpload))
    );
    e.barrier(&v)?;
    e.copy_to_texture(&src, 0, &t, 16)?;
    e.transition(&t)?;
    assert!(q.submit(e.finish()?).is_err());
    assert_eq!(b.barriers.get(), 2);
    q.write_buffer(&src, 0, &[0; 64])?;
    let mut e = d.encoder();
    e.copy_buffer(&src, 0, &v)?;
    e.barrier(&v)?;
    q.submit(e.finish()?)?;
    assert!(v.inner.initialized());
    Ok(())
}

#[test]
fn failed_submit_does_not_publish() -> TestResult<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, Usage::Staging);
    b.reject.set(true);
    assert!(matches!(
        q.write_buffer(&src, 0, &[0; 64]),
        Err(QueueError::Backend(_))
    ));
    assert!(!src.inner.initialized());
    assert_eq!(q.pending(), 0);
    Ok(())
}

#[test]
fn ownership_survives_wait_failure() -> TestResult<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, Usage::Staging);
    let weak = src.raw_weak();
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
fn frame_abandon_and_close() -> TestResult<()> {
    let (d, mut q, mut s) = Device::validation();
    let c = frame(&d, &mut s)?;
    assert!(matches!(
        s.acquire(),
        Err(SurfaceError::Lease(LeaseError::Busy))
    ));
    assert_eq!(s.close(), Err(SurfaceError::Lease(LeaseError::Busy)));
    drop(c);
    drop(s.acquire()?);
    assert!(matches!(
        q.submit(frame(&d, &mut s)?),
        Err(QueueError::FrameSubmissionMismatch)
    ));
    let c = frame(&d, &mut s)?;
    let done = q.submit_frame(c)?;
    assert!(!done.is_complete()?);
    done.wait()?;
    q.collect()?;
    assert_eq!(q.pending(), 0);
    s.close()?;
    s.close()?;
    assert!(matches!(
        s.acquire(),
        Err(SurfaceError::Lease(LeaseError::Closed))
    ));
    Ok(())
}

#[test]
fn failure_before_and_after_acceptance() -> TestResult<()> {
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
        Err(QueueError::Presentation(_))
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
fn binding_without_draw_is_not_a_read() -> TestResult<()> {
    let (d, mut q, _) = model();
    let mut e = d.encoder();
    e.begin_render(render(Target::Texture(&tex(&d, TextureUsage::Color))))?;
    e.bind_vertex_buffer(&buf(&d, Usage::Vertex))?;
    e.bind_index_buffer(&buf(&d, Usage::Index))?;
    e.end_render()?;
    q.submit(e.finish()?)?.wait()?;
    Ok(())
}

#[test]
fn waiting_later_retires_prefix() -> TestResult<()> {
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
fn failed_drop_retains_until_retry() -> TestResult<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, Usage::Uniform);
    let weak = src.raw_weak();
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
fn close_blocks_inflight_frame() -> TestResult<()> {
    let (d, mut q, mut s) = Device::validation();
    let done = q.submit_frame(frame(&d, &mut s)?)?;
    assert_eq!(s.close(), Err(SurfaceError::Lease(LeaseError::Busy)));
    done.wait()?;
    Ok(s.close()?)
}

#[test]
fn last_observer_transfers_to_backend() -> TestResult<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, Usage::Uniform);
    let weak = src.raw_weak();
    drop(q.write_buffer(&src, 0, &[0; 64])?);
    drop(src);
    b.wait_error.set(true);
    drop(q);
    assert_eq!(b.retired.get(), 1);
    assert!(weak.upgrade().is_none());
    Ok(())
}

#[test]
fn overwritten_bindings_and_access_plan() -> TestResult<()> {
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
    upload.barrier(&v)?;
    upload.barrier(&i)?;
    q.submit(upload.finish()?)?;
    assert!(b
        .trace
        .borrow()
        .iter()
        .any(|x| x.id == src.id() && x.from == Access::Written && x.to == Access::Read));
    q.submit(draw)?.wait()?;
    let plan = b.trace.borrow();
    assert_eq!(plan.len(), 4);
    assert!(plan
        .iter()
        .any(|x| x.id == u.id() && x.from == Access::Written && x.to == Access::Read));
    Ok(())
}

#[test]
fn frame_transitions_and_rejection() -> TestResult<()> {
    let (d, mut q, b) = model();
    let (mut s, _) = window(&d);
    let done = q.submit_frame(frame(&d, &mut s)?)?;
    let plan = b.trace.borrow();
    assert_eq!(plan.len(), 2);
    assert_eq!(plan[0].from, Access::Empty);
    assert_eq!(plan[0].to, Access::Written);
    assert_eq!(plan[1].from, Access::Written);
    assert_eq!(plan[1].to, Access::Presented);
    done.wait()?;
    Ok(s.close()?)
}

#[test]
fn dropping_surface_retains_display_through_completion() -> TestResult<()> {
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
fn display_can_defer_close_after_gpu_completion() -> TestResult<()> {
    let (d, mut q, _) = model();
    let (mut s, w) = window(&d);
    q.submit_frame(frame(&d, &mut s)?)?.wait()?;
    w.display_busy.set(true);
    assert_eq!(s.close(), Err(SurfaceError::Display(DisplayError::Busy)));
    w.display_busy.set(false);
    s.close()?;
    assert!(matches!(
        s.acquire(),
        Err(SurfaceError::Lease(LeaseError::Closed))
    ));
    Ok(())
}

#[test]
fn s0_upload_without_draw() -> TestResult<()> {
    let (d, mut q, _) = model();
    let src = buf(&d, Usage::Staging);
    let t = tex(&d, TextureUsage::Sampled);
    let mut e = d.encoder();
    e.copy_to_texture(&src, 0, &t, 16)?;
    e.transition(&t)?;
    let c = e.finish()?;
    assert!(!t.inner.initialized());
    assert_eq!(t.inner.last(), Access::Empty);
    q.write_buffer(&src, 0, &[1; 64])?;
    let done = q.submit(c)?;
    assert!(!done.is_complete()?);
    assert!(t.inner.initialized());
    assert_eq!(t.inner.last(), Access::Read);
    assert_eq!(src.inner.last(), Access::Read);
    done.wait()?;
    assert_eq!(q.pending(), 0);
    Ok(())
}

#[test]
fn s0_present_error() -> TestResult<()> {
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
        Err(QueueError::Presentation(_))
    ));
    assert_eq!(w.presented.get(), 0);
    assert_eq!(q.pending(), 1);
    assert!(r.initialized());
    assert_eq!(r.last(), Access::Presented);
    assert_eq!(s.close(), Err(SurfaceError::Lease(LeaseError::Busy)));
    drop(s.acquire()?);
    assert_eq!(s.close(), Err(SurfaceError::Lease(LeaseError::Busy)));
    q.drain()?;
    Ok(s.close()?)
}

#[test]
fn s0_same_texture_two_submissions() -> TestResult<()> {
    let (d, mut q, _) = model();
    let t = tex(&d, TextureUsage::Color);
    let weak = t.raw_weak();
    let record = || -> TestResult<_> {
        let mut e = d.encoder();
        e.begin_render(render(Target::Texture(&t)))?;
        e.end_render()?;
        Ok(e.finish()?)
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
fn s0_display_busy_after_wait() -> TestResult<()> {
    let (d, mut q, _) = model();
    let (mut s, w) = window(&d);
    q.submit_frame(frame(&d, &mut s)?)?.wait()?;
    w.display_busy.set(true);
    assert_eq!(s.close(), Err(SurfaceError::Display(DisplayError::Busy)));
    drop(s.acquire()?);
    w.display_busy.set(false);
    Ok(s.close()?)
}

#[test]
fn two_encoders_share_identity_but_not_uploads() -> TestResult<()> {
    let (d, mut q, validator) = model();
    let src = buf(&d, Usage::Staging);
    q.write_buffer(&src, 0, &[1; 64])?;
    let t = tex(&d, TextureUsage::Sampled);
    let alias = t.clone();
    let other = tex(&d, TextureUsage::Sampled);
    let mut a = d.encoder();
    let mut b = d.encoder();
    a.copy_to_texture(&src, 0, &t, 16)?;
    assert_eq!(
        a.transition(&other),
        Err(CommandError::Recording(RecordingError::NoPendingUpload))
    );
    assert_eq!(
        b.transition(&alias),
        Err(CommandError::Recording(RecordingError::NoPendingUpload))
    );
    b.copy_to_texture(&src, 0, &alias, 16)?;
    b.transition(&t)?;
    q.submit(b.finish()?)?;
    assert_eq!(t.inner.last(), Access::Read);
    assert_eq!(
        a.copy_to_texture(&src, 0, &alias, 16),
        Err(CommandError::Recording(
            RecordingError::PreviousUploadNeedsBarrier
        ))
    );
    a.transition(&alias)?;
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
            (Access::Read, Access::Written),
            (Access::Written, Access::Read)
        ]
    );
    Ok(q.drain()?)
}

#[test]
fn readback_failure_keeps_published_state() -> TestResult<()> {
    let (d, mut q, _) = model();
    let color = tex(&d, TextureUsage::Color);
    let mut e = d.encoder();
    e.begin_render(render(Target::Texture(&color)))?;
    e.end_render()?;
    q.submit(e.finish()?)?;
    assert!(matches!(q.read_rgba(&color), Err(QueueError::Backend(_))));
    assert_eq!(q.pending(), 0);
    assert_eq!(color.inner.last(), Access::Written);
    Ok(())
}
