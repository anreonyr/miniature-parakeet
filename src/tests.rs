use crate::{
    backend::DisplayError,
    headless::{
        command::{CommandEncoder, CommandError, PassError, RenderDesc},
        device::{
            Attribute, Binding, Buffer, BufferDesc, Device as D, DeviceError, Format, Pipeline,
            PipelineDesc, Slot, Texture, TextureDesc, TextureUsage, Usage,
        },
        queue::Queue as Q,
        read_rgba,
        resource::{Access, RecordingError, StateError},
        submit::{submit, SubmitError},
        write_buffer, ReadbackError, WriteError,
    },
    presentation::{
        present, CloseError, FrameCommandBuffer, FrameEncoder, FrameRenderDesc, LeaseError,
        PresentError, Presenter as P, SurfaceError,
    },
    validation::{Validator, Window},
};
use std::rc::Rc;

type Device = D<Validator>;
type Queue = Q<Validator>;
type Presenter = P<Validator>;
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

fn render<'a>(color: &'a Texture<Validator>) -> RenderDesc<'a, Validator> {
    RenderDesc {
        color,
        depth: None,
        clear: [0.; 4],
    }
}

fn frame(d: &Device, s: &mut Presenter) -> TestResult<FrameCommandBuffer<Validator>> {
    let mut e = FrameEncoder::new(d, s.acquire()?);
    e.begin_render(FrameRenderDesc {
        depth: None,
        clear: [0.; 4],
    })?
    .end();
    Ok(e.finish()?)
}

fn window(d: &Device) -> (Presenter, Rc<Window>) {
    let w = Rc::new(Window::default());
    (
        Presenter::new(d.clone(), Box::new(w.clone()), Format::Rgba8, (4, 4)),
        w,
    )
}

#[test]
fn foreign_device() {
    let (d, mut q, _) = model();
    let (other, _, _) = model();
    assert!(matches!(
        submit(&mut q, CommandEncoder::new(&other).finish().unwrap()),
        Err(SubmitError::ForeignDevice)
    ));
    assert!(matches!(
        write_buffer(&mut q, &buf(&other, Usage::Uniform), 0, &[0; 64]),
        Err(WriteError::Command(CommandError::ForeignDevice))
    ));
    assert!(matches!(
        CommandEncoder::new(&d).begin_render(render(&tex(&other, TextureUsage::Color))),
        Err(CommandError::ForeignDevice)
    ));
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
        write_buffer(&mut q, &b, 4, &[0; 4]).err(),
        Some(WriteError::Submit(SubmitError::State(
            StateError::UninitializedPartialWrite
        )))
    );
    write_buffer(&mut q, &b, 0, &[0; 64]).unwrap();
    assert_eq!(
        write_buffer(&mut q, &b, u64::MAX, &[1; 4]).err(),
        Some(WriteError::Command(CommandError::InvalidWriteRange))
    );
    assert!(write_buffer(&mut q, &b, 60, &[0; 4]).is_ok());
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
    let target = tex(&d, TextureUsage::Color);
    let mut e = CommandEncoder::new(&d);
    let mut pass = e.begin_render(render(&target))?;
    assert_eq!(
        pass.draw_indexed(3),
        Err(CommandError::Pass(PassError::MissingPipeline))
    );
    pass.bind_pipeline(&pipeline(&d, &[]))?;
    assert_eq!(
        pass.bind_resources(&b),
        Err(CommandError::Pass(PassError::IncompatibleBindingLayout))
    );
    pass.bind_pipeline(&pipeline(&d, &l))?;
    assert_eq!(
        pass.draw_indexed(3),
        Err(CommandError::Pass(PassError::MissingBindings))
    );
    pass.bind_resources(&b)?;
    assert_eq!(
        pass.draw_indexed(3),
        Err(CommandError::Pass(PassError::VerticesTooShort))
    );
    pass.bind_vertex_buffer(&buf(&d, Usage::Vertex))?;
    assert_eq!(
        pass.draw_indexed(3),
        Err(CommandError::Pass(PassError::IndicesTooShort))
    );
    pass.bind_index_buffer(&buf(&d, Usage::Index))?;
    assert_eq!(
        pass.draw_indexed(33),
        Err(CommandError::Pass(PassError::IndicesTooShort))
    );
    pass.draw_indexed(3)?;
    pass.end();
    e.finish()?;
    Ok(())
}

#[test]
fn invalid_pass() {
    let (d, _, _) = model();
    let mut e = CommandEncoder::new(&d);
    let t = tex(&d, TextureUsage::Color);
    assert!(matches!(
        e.begin_render(RenderDesc {
            depth: Some(&t),
            ..render(&t)
        }),
        Err(CommandError::InvalidDepthAttachment)
    ));
}

#[test]
fn transfer_protocol() -> TestResult<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, Usage::Staging);
    let v = buf(&d, Usage::Vertex);
    let t = tex(&d, TextureUsage::Sampled);
    let mut e = CommandEncoder::new(&d);
    e.copy_buffer(&src, 0, &v)?;
    assert!(matches!(
        e.finish(),
        Err(CommandError::Recording(RecordingError::UnfinishedUpload))
    ));
    let mut e = CommandEncoder::new(&d);
    e.copy_buffer(&src, 0, &v)?;
    assert_eq!(
        e.transition(&t),
        Err(CommandError::Recording(RecordingError::NoPendingUpload))
    );
    e.barrier(&v)?;
    e.copy_to_texture(&src, 0, &t, 16)?;
    e.transition(&t)?;
    assert!(submit(&mut q, e.finish()?).is_err());
    assert_eq!(b.barriers.get(), 2);
    write_buffer(&mut q, &src, 0, &[0; 64])?;
    let mut e = CommandEncoder::new(&d);
    e.copy_buffer(&src, 0, &v)?;
    e.barrier(&v)?;
    submit(&mut q, e.finish()?)?;
    assert!(v.inner.initialized());
    Ok(())
}

#[test]
fn failed_submit_does_not_publish() -> TestResult<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, Usage::Staging);
    b.reject.set(true);
    assert!(matches!(
        write_buffer(&mut q, &src, 0, &[0; 64]),
        Err(WriteError::Submit(SubmitError::Backend(_)))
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
    drop(write_buffer(&mut q, &src, 0, &[0; 64])?);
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
    assert_eq!(s.close(), Err(CloseError::Lease(LeaseError::Busy)));
    drop(c);
    drop(s.acquire()?);
    let c = frame(&d, &mut s)?;
    let done = present(&mut q, &mut s, c)?;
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
    let c = frame(&d, &mut s)?;
    assert!(present(&mut q, &mut s, c).is_err());
    assert_eq!(q.pending(), 0);
    assert_eq!(w.returned.get(), 1);
    b.reject.set(false);
    w.fail.set(true);
    let c = frame(&d, &mut s)?;
    assert!(matches!(
        present(&mut q, &mut s, c),
        Err(PresentError::Display { .. })
    ));
    assert_eq!(q.pending(), 1);
    q.drain()?;
    assert_eq!(w.returned.get(), 2);
    w.fail.set(false);
    let c = frame(&d, &mut s)?;
    present(&mut q, &mut s, c)?.wait()?;
    assert_eq!(w.presented.get(), 1);
    assert_eq!(w.returned.get(), 3);
    Ok(())
}

#[test]
fn binding_without_draw_is_not_a_read() -> TestResult<()> {
    let (d, mut q, _) = model();
    let target = tex(&d, TextureUsage::Color);
    let mut e = CommandEncoder::new(&d);
    let mut pass = e.begin_render(render(&target))?;
    pass.bind_vertex_buffer(&buf(&d, Usage::Vertex))?;
    pass.bind_index_buffer(&buf(&d, Usage::Index))?;
    pass.end();
    submit(&mut q, e.finish()?)?.wait()?;
    Ok(())
}

#[test]
fn waiting_later_retires_prefix() -> TestResult<()> {
    let (d, mut q, _) = model();
    let a = submit(&mut q, CommandEncoder::new(&d).finish()?)?;
    let b = submit(&mut q, CommandEncoder::new(&d).finish()?)?;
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
    let done = write_buffer(&mut q, &src, 0, &[1; 64])?;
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
    let c = frame(&d, &mut s)?;
    let done = present(&mut q, &mut s, c)?;
    assert_eq!(s.close(), Err(CloseError::Lease(LeaseError::Busy)));
    done.wait()?;
    Ok(s.close()?)
}

#[test]
fn last_observer_transfers_to_backend() -> TestResult<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, Usage::Uniform);
    let weak = src.raw_weak();
    drop(write_buffer(&mut q, &src, 0, &[0; 64])?);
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
    let mut e = CommandEncoder::new(&d);
    let mut pass = e.begin_render(render(&t))?;
    pass.bind_pipeline(&p)?;
    pass.bind_resources(&d.create_bindings(&p, vec![Binding::Uniform(buf(&d, Usage::Uniform))])?)?;
    pass.bind_vertex_buffer(&buf(&d, Usage::Vertex))?;
    pass.bind_index_buffer(&buf(&d, Usage::Index))?;
    pass.bind_resources(&group)?;
    pass.bind_vertex_buffer(&v)?;
    pass.bind_index_buffer(&i)?;
    pass.draw_indexed(3)?;
    pass.end();
    let draw = e.finish()?;
    write_buffer(&mut q, &src, 0, &[0; 64])?;
    write_buffer(&mut q, &u, 0, &[1; 64])?;
    let mut upload = CommandEncoder::new(&d);
    upload.copy_buffer(&src, 0, &v)?;
    upload.copy_buffer(&src, 0, &i)?;
    let dummy = tex(&d, TextureUsage::Color);
    upload.begin_render(render(&dummy))?.end();
    upload.barrier(&v)?;
    upload.barrier(&i)?;
    submit(&mut q, upload.finish()?)?;
    assert!(b
        .trace
        .borrow()
        .iter()
        .any(|x| x.id == src.id() && x.from == Access::Written && x.to == Access::Read));
    submit(&mut q, draw)?.wait()?;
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
    let c = frame(&d, &mut s)?;
    let done = present(&mut q, &mut s, c)?;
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
    let f = frame(&d, &mut s)?;
    let c = present(&mut q, &mut s, f)?;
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
    let c = frame(&d, &mut s)?;
    present(&mut q, &mut s, c)?.wait()?;
    w.display_busy.set(true);
    assert_eq!(s.close(), Err(CloseError::Display(DisplayError::Busy)));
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
    let mut e = CommandEncoder::new(&d);
    e.copy_to_texture(&src, 0, &t, 16)?;
    e.transition(&t)?;
    let c = e.finish()?;
    assert!(!t.inner.initialized());
    assert_eq!(t.inner.last(), Access::Empty);
    write_buffer(&mut q, &src, 0, &[1; 64])?;
    let done = submit(&mut q, c)?;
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
    let mut e = FrameEncoder::new(&d, s.acquire()?);
    e.begin_render(FrameRenderDesc {
        depth: None,
        clear: [0.; 4],
    })?
    .end();
    w.fail.set(true);
    match present(&mut q, &mut s, e.finish()?) {
        Err(PresentError::Display { done, .. }) => {
            assert_eq!(w.presented.get(), 0);
            assert_eq!(q.pending(), 1);
            assert_eq!(s.close(), Err(CloseError::Lease(LeaseError::Busy)));
            drop(s.acquire()?);
            assert_eq!(s.close(), Err(CloseError::Lease(LeaseError::Busy)));
            done.wait()?;
        }
        other => panic!("expected PresentError::Display with completion, got {other:?}"),
    }
    Ok(s.close()?)
}

#[test]
fn s0_same_texture_two_submissions() -> TestResult<()> {
    let (d, mut q, _) = model();
    let t = tex(&d, TextureUsage::Color);
    let weak = t.raw_weak();
    let record = || -> TestResult<_> {
        let mut e = CommandEncoder::new(&d);
        e.begin_render(render(&t))?.end();
        Ok(e.finish()?)
    };
    let a = submit(&mut q, record()?)?;
    let b = submit(&mut q, record()?)?;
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
    let c = frame(&d, &mut s)?;
    present(&mut q, &mut s, c)?.wait()?;
    w.display_busy.set(true);
    assert_eq!(s.close(), Err(CloseError::Display(DisplayError::Busy)));
    drop(s.acquire()?);
    w.display_busy.set(false);
    Ok(s.close()?)
}

#[test]
fn two_encoders_share_identity_but_not_uploads() -> TestResult<()> {
    let (d, mut q, validator) = model();
    let src = buf(&d, Usage::Staging);
    write_buffer(&mut q, &src, 0, &[1; 64])?;
    let t = tex(&d, TextureUsage::Sampled);
    let alias = t.clone();
    let other = tex(&d, TextureUsage::Sampled);
    let mut a = CommandEncoder::new(&d);
    let mut b = CommandEncoder::new(&d);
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
    submit(&mut q, b.finish()?)?;
    assert_eq!(t.inner.last(), Access::Read);
    assert_eq!(
        a.copy_to_texture(&src, 0, &alias, 16),
        Err(CommandError::Recording(
            RecordingError::PreviousUploadNeedsBarrier
        ))
    );
    a.transition(&alias)?;
    submit(&mut q, a.finish()?)?;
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
    let mut e = CommandEncoder::new(&d);
    e.begin_render(render(&color))?.end();
    submit(&mut q, e.finish()?)?;
    assert!(matches!(
        read_rgba(&mut q, &color),
        Err(ReadbackError::Backend(_))
    ));
    assert_eq!(q.pending(), 0);
    assert_eq!(color.inner.last(), Access::Written);
    Ok(())
}

#[test]
fn readback_uninitialized_texture_returns_state_error() -> TestResult<()> {
    let (d, mut q, _) = model();
    let color = tex(&d, TextureUsage::Color);
    assert_eq!(
        read_rgba(&mut q, &color).err(),
        Some(ReadbackError::State(StateError::ReadBeforeWrite))
    );
    assert_eq!(color.inner.last(), Access::Empty);
    Ok(())
}
