use crate::{
    backend::DisplayError,
    command::{Command, CommandBuffer, CommandError, Draw, PassError, RecordingError, RenderPass},
    device::{
        Attribute, Binding, Buffer, BufferDesc, BufferUsage, Device as D, DeviceError, Format,
        Pipeline, PipelineDesc, Slot, Texture, TextureDesc, TextureUsage,
    },
    presentation::{
        present, AcquireError, CloseError, Frame, LeaseError, PresentError, Presenter as P,
    },
    queue::{Access, AccessError, Completion, Queue as Q, ReadbackError, SubmitError, WriteError},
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

fn buf(d: &Device, usage: BufferUsage) -> Buffer<Validator> {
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

fn clear_pass(color: &Texture<Validator>) -> Command<'static, Validator> {
    Command::Render(RenderPass {
        color: color.into(),
        depth: None,
        clear: [0.; 4],
        draws: vec![],
    })
}

fn present_clear(
    q: &mut Queue,
    s: &mut Presenter,
    frame: Frame<Validator>,
) -> Result<Completion, PresentError> {
    present(q, s, frame, |color| {
        vec![Command::Render(RenderPass {
            color,
            depth: None,
            clear: [0.; 4],
            draws: vec![],
        })]
    })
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
        q.submit(CommandBuffer::compile(&other, []).unwrap()),
        Err(SubmitError::ForeignDevice)
    ));
    assert!(matches!(
        q.write_buffer(&buf(&other, BufferUsage::Uniform), 0, &[0; 64]),
        Err(WriteError::Command(CommandError::ForeignDevice))
    ));
    assert!(matches!(
        CommandBuffer::compile(&d, [clear_pass(&tex(&other, TextureUsage::Color))]),
        Err(CommandError::ForeignDevice)
    ));
}

#[test]
fn invalid_memory_and_range() {
    let (d, mut q, _) = model();
    assert!(matches!(
        d.create_buffer(BufferDesc {
            usage: BufferUsage::Index,
            size: 63,
        }),
        Err(DeviceError::InvalidBufferSize)
    ));
    let b = buf(&d, BufferUsage::Uniform);
    assert_eq!(
        q.write_buffer(&b, 4, &[0; 4]).err(),
        Some(WriteError::Submit(SubmitError::Access(
            AccessError::UninitializedPartialWrite
        )))
    );
    q.write_buffer(&b, 0, &[0; 64]).unwrap();
    assert_eq!(
        q.write_buffer(&b, u64::MAX, &[1; 4]).err(),
        Some(WriteError::Command(CommandError::InvalidWriteRange))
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
        d.create_bindings(&p, vec![Binding::Uniform(buf(&d, BufferUsage::Index))]),
        Err(DeviceError::InvalidUniformBinding)
    ));
    assert!(matches!(
        d.create_bindings(
            &pipeline(&d, &[Slot::Uniform(80)]),
            vec![Binding::Uniform(buf(&d, BufferUsage::Uniform))]
        ),
        Err(DeviceError::InvalidUniformBinding)
    ));
    let b = d.create_bindings(&p, vec![Binding::Uniform(buf(&d, BufferUsage::Uniform))])?;
    let target = tex(&d, TextureUsage::Color);
    let compile_draws = |draws| {
        CommandBuffer::compile(
            &d,
            [Command::Render(RenderPass {
                color: (&target).into(),
                depth: None,
                clear: [0.; 4],
                draws,
            })],
        )
    };
    assert_eq!(
        compile_draws(vec![Draw::Indexed(3)]).err(),
        Some(CommandError::Pass(PassError::MissingPipeline))
    );
    assert_eq!(
        compile_draws(vec![
            Draw::Pipeline(pipeline(&d, &[])),
            Draw::Resources(b.clone()),
        ])
        .err(),
        Some(CommandError::Pass(PassError::IncompatibleBindingLayout))
    );
    assert_eq!(
        compile_draws(vec![Draw::Pipeline(pipeline(&d, &l)), Draw::Indexed(3)]).err(),
        Some(CommandError::Pass(PassError::MissingBindings))
    );
    assert_eq!(
        compile_draws(vec![
            Draw::Pipeline(pipeline(&d, &l)),
            Draw::Resources(b.clone()),
            Draw::Indexed(3),
        ])
        .err(),
        Some(CommandError::Pass(PassError::VerticesTooShort))
    );
    assert_eq!(
        compile_draws(vec![
            Draw::Pipeline(pipeline(&d, &l)),
            Draw::Resources(b.clone()),
            Draw::Vertices(buf(&d, BufferUsage::Vertex)),
            Draw::Indexed(3),
        ])
        .err(),
        Some(CommandError::Pass(PassError::IndicesTooShort))
    );
    assert_eq!(
        compile_draws(vec![
            Draw::Pipeline(pipeline(&d, &l)),
            Draw::Resources(b.clone()),
            Draw::Vertices(buf(&d, BufferUsage::Vertex)),
            Draw::Indices(buf(&d, BufferUsage::Index)),
            Draw::Indexed(33),
        ])
        .err(),
        Some(CommandError::Pass(PassError::IndicesTooShort))
    );
    compile_draws(vec![
        Draw::Pipeline(pipeline(&d, &l)),
        Draw::Resources(b),
        Draw::Vertices(buf(&d, BufferUsage::Vertex)),
        Draw::Indices(buf(&d, BufferUsage::Index)),
        Draw::Indexed(3),
    ])?;
    Ok(())
}

#[test]
fn invalid_pass() {
    let (d, _, _) = model();
    let t = tex(&d, TextureUsage::Color);
    assert!(matches!(
        CommandBuffer::compile(
            &d,
            [Command::Render(RenderPass {
                color: (&t).into(),
                depth: Some(t.clone()),
                clear: [0.; 4],
                draws: vec![],
            })]
        ),
        Err(CommandError::InvalidDepthAttachment)
    ));
}

#[test]
fn transfer_protocol() -> TestResult<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, BufferUsage::Staging);
    let v = buf(&d, BufferUsage::Vertex);
    let t = tex(&d, TextureUsage::Sampled);
    assert!(matches!(
        CommandBuffer::compile(
            &d,
            [Command::CopyBuffer {
                src: src.clone(),
                offset: 0,
                dst: v.clone(),
            }]
        ),
        Err(CommandError::Recording(RecordingError::UnfinishedUpload))
    ));
    assert_eq!(
        CommandBuffer::compile(
            &d,
            [
                Command::CopyBuffer {
                    src: src.clone(),
                    offset: 0,
                    dst: v.clone(),
                },
                Command::Transition(t.clone()),
            ]
        )
        .err(),
        Some(CommandError::Recording(RecordingError::NoPendingUpload))
    );
    let upload = CommandBuffer::compile(
        &d,
        [
            Command::CopyBuffer {
                src: src.clone(),
                offset: 0,
                dst: v.clone(),
            },
            Command::Barrier(v.clone()),
            Command::CopyToTexture {
                src: src.clone(),
                offset: 0,
                dst: t.clone(),
                pitch: 16,
            },
            Command::Transition(t),
        ],
    )?;
    assert!(q.submit(upload).is_err());
    assert_eq!(b.barriers.get(), 2);
    q.write_buffer(&src, 0, &[0; 64])?;
    let retry = CommandBuffer::compile(
        &d,
        [
            Command::CopyBuffer {
                src,
                offset: 0,
                dst: v.clone(),
            },
            Command::Barrier(v.clone()),
        ],
    )?;
    q.submit(retry)?;
    assert!(q.access(&v.inner).is_initialized());
    Ok(())
}

#[test]
fn failed_submit_does_not_publish() -> TestResult<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, BufferUsage::Staging);
    b.reject.set(true);
    assert!(matches!(
        q.write_buffer(&src, 0, &[0; 64]),
        Err(WriteError::Submit(SubmitError::Backend(_)))
    ));
    assert!(!q.access(&src.inner).is_initialized());
    assert_eq!(q.pending(), 0);
    Ok(())
}

#[test]
fn ownership_survives_wait_failure() -> TestResult<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, BufferUsage::Staging);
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
    let (_, mut q, mut s) = Device::validation();
    let f = s.acquire()?;
    assert!(matches!(
        s.acquire(),
        Err(AcquireError::Lease(LeaseError::Busy))
    ));
    assert_eq!(s.close(), Err(CloseError::Lease(LeaseError::Busy)));
    drop(f);
    drop(s.acquire()?);
    let f = s.acquire()?;
    let done = present_clear(&mut q, &mut s, f)?;
    assert!(!done.is_complete()?);
    done.wait()?;
    q.collect()?;
    assert_eq!(q.pending(), 0);
    s.close()?;
    s.close()?;
    assert!(matches!(
        s.acquire(),
        Err(AcquireError::Lease(LeaseError::Closed))
    ));
    Ok(())
}

#[test]
fn failure_before_and_after_acceptance() -> TestResult<()> {
    let (d, mut q, b) = model();
    let (mut s, w) = window(&d);
    b.reject.set(true);
    let f = s.acquire()?;
    assert!(present_clear(&mut q, &mut s, f).is_err());
    assert_eq!(q.pending(), 0);
    assert_eq!(w.returned.get(), 1);
    b.reject.set(false);
    w.fail.set(true);
    let f = s.acquire()?;
    assert!(matches!(
        present_clear(&mut q, &mut s, f),
        Err(PresentError::Display { .. })
    ));
    assert_eq!(q.pending(), 1);
    q.drain()?;
    assert_eq!(w.returned.get(), 2);
    w.fail.set(false);
    let f = s.acquire()?;
    present_clear(&mut q, &mut s, f)?.wait()?;
    assert_eq!(w.presented.get(), 1);
    assert_eq!(w.returned.get(), 3);
    Ok(())
}

#[test]
fn binding_without_draw_is_not_a_read() -> TestResult<()> {
    let (d, mut q, _) = model();
    let target = tex(&d, TextureUsage::Color);
    let cmd = CommandBuffer::compile(
        &d,
        [Command::Render(RenderPass {
            color: (&target).into(),
            depth: None,
            clear: [0.; 4],
            draws: vec![
                Draw::Vertices(buf(&d, BufferUsage::Vertex)),
                Draw::Indices(buf(&d, BufferUsage::Index)),
            ],
        })],
    )?;
    q.submit(cmd)?.wait()?;
    Ok(())
}

#[test]
fn waiting_later_retires_prefix() -> TestResult<()> {
    let (d, mut q, _) = model();
    let a = q.submit(CommandBuffer::compile(&d, [])?)?;
    let b = q.submit(CommandBuffer::compile(&d, [])?)?;
    b.wait()?;
    assert!(a.is_complete()?);
    q.collect()?;
    assert_eq!(q.pending(), 0);
    Ok(())
}

#[test]
fn failed_drop_retains_until_retry() -> TestResult<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, BufferUsage::Uniform);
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
    let (_, mut q, mut s) = Device::validation();
    let f = s.acquire()?;
    let done = present_clear(&mut q, &mut s, f)?;
    assert_eq!(s.close(), Err(CloseError::Lease(LeaseError::Busy)));
    done.wait()?;
    Ok(s.close()?)
}

#[test]
fn last_observer_transfers_to_backend() -> TestResult<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, BufferUsage::Uniform);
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
fn overwritten_bindings_and_access_transitions() -> TestResult<()> {
    let (d, mut q, b) = model();
    let src = buf(&d, BufferUsage::Staging);
    let v = buf(&d, BufferUsage::Vertex);
    let i = buf(&d, BufferUsage::Index);
    let u = buf(&d, BufferUsage::Uniform);
    let p = pipeline(&d, &[Slot::Uniform(16)]);
    let group = d.create_bindings(&p, vec![Binding::Uniform(u.clone())])?;
    let t = tex(&d, TextureUsage::Color);
    let draw = CommandBuffer::compile(
        &d,
        [Command::Render(RenderPass {
            color: (&t).into(),
            depth: None,
            clear: [0.; 4],
            draws: vec![
                Draw::Pipeline(p.clone()),
                Draw::Resources(
                    d.create_bindings(&p, vec![Binding::Uniform(buf(&d, BufferUsage::Uniform))])?,
                ),
                Draw::Vertices(buf(&d, BufferUsage::Vertex)),
                Draw::Indices(buf(&d, BufferUsage::Index)),
                Draw::Resources(group),
                Draw::Vertices(v.clone()),
                Draw::Indices(i.clone()),
                Draw::Indexed(3),
            ],
        })],
    )?;
    q.write_buffer(&src, 0, &[0; 64])?;
    q.write_buffer(&u, 0, &[1; 64])?;
    let dummy = tex(&d, TextureUsage::Color);
    let upload = CommandBuffer::compile(
        &d,
        [
            Command::CopyBuffer {
                src: src.clone(),
                offset: 0,
                dst: v.clone(),
            },
            Command::CopyBuffer {
                src: src.clone(),
                offset: 0,
                dst: i.clone(),
            },
            clear_pass(&dummy),
            Command::Barrier(v),
            Command::Barrier(i),
        ],
    )?;
    q.submit(upload)?;
    assert!(b
        .trace
        .borrow()
        .iter()
        .any(|x| x.id == src.id() && x.from == Access::Written && x.to == Access::Read));
    q.submit(draw)?.wait()?;
    let dependencies = b.trace.borrow();
    assert_eq!(dependencies.len(), 4);
    assert!(dependencies
        .iter()
        .any(|x| x.id == u.id() && x.from == Access::Written && x.to == Access::Read));
    Ok(())
}

#[test]
fn frame_transitions_and_rejection() -> TestResult<()> {
    let (d, mut q, b) = model();
    let (mut s, _) = window(&d);
    let f = s.acquire()?;
    let done = present_clear(&mut q, &mut s, f)?;
    let dependencies = b.trace.borrow();
    assert_eq!(dependencies.len(), 2);
    assert_eq!(dependencies[0].from, Access::Empty);
    assert_eq!(dependencies[0].to, Access::Written);
    assert_eq!(dependencies[1].from, Access::Written);
    assert_eq!(dependencies[1].to, Access::Presented);
    done.wait()?;
    Ok(s.close()?)
}

#[test]
fn dropping_presenter_retains_display_through_completion() -> TestResult<()> {
    let (d, mut q, _) = model();
    let (mut s, w) = window(&d);
    let weak = Rc::downgrade(&w);
    let f = s.acquire()?;
    let c = present_clear(&mut q, &mut s, f)?;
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
    let f = s.acquire()?;
    present_clear(&mut q, &mut s, f)?.wait()?;
    w.display_busy.set(true);
    assert_eq!(s.close(), Err(CloseError::Display(DisplayError::Busy)));
    w.display_busy.set(false);
    s.close()?;
    assert!(matches!(
        s.acquire(),
        Err(AcquireError::Lease(LeaseError::Closed))
    ));
    Ok(())
}

#[test]
fn upload_without_draw() -> TestResult<()> {
    let (d, mut q, _) = model();
    let src = buf(&d, BufferUsage::Staging);
    let t = tex(&d, TextureUsage::Sampled);
    let c = CommandBuffer::compile(
        &d,
        [
            Command::CopyToTexture {
                src: src.clone(),
                offset: 0,
                dst: t.clone(),
                pitch: 16,
            },
            Command::Transition(t.clone()),
        ],
    )?;
    assert!(!q.access(&t.inner).is_initialized());
    assert_eq!(q.access(&t.inner), Access::Empty);
    q.write_buffer(&src, 0, &[1; 64])?;
    let done = q.submit(c)?;
    assert!(!done.is_complete()?);
    assert!(q.access(&t.inner).is_initialized());
    assert_eq!(q.access(&t.inner), Access::Read);
    assert_eq!(q.access(&src.inner), Access::Read);
    done.wait()?;
    assert_eq!(q.pending(), 0);
    Ok(())
}

#[test]
fn present_display_error_keeps_inflight_until_wait() -> TestResult<()> {
    let (d, mut q, _) = model();
    let (mut s, w) = window(&d);
    let f = s.acquire()?;
    w.fail.set(true);
    match present_clear(&mut q, &mut s, f) {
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
fn same_texture_two_submissions() -> TestResult<()> {
    let (d, mut q, _) = model();
    let t = tex(&d, TextureUsage::Color);
    let weak = t.raw_weak();
    let record = || CommandBuffer::compile(&d, [clear_pass(&t)]);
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
fn display_busy_after_wait() -> TestResult<()> {
    let (d, mut q, _) = model();
    let (mut s, w) = window(&d);
    let f = s.acquire()?;
    present_clear(&mut q, &mut s, f)?.wait()?;
    w.display_busy.set(true);
    assert_eq!(s.close(), Err(CloseError::Display(DisplayError::Busy)));
    drop(s.acquire()?);
    w.display_busy.set(false);
    Ok(s.close()?)
}

#[test]
fn two_compilations_share_identity_but_not_uploads() -> TestResult<()> {
    let (d, mut q, validator) = model();
    let src = buf(&d, BufferUsage::Staging);
    q.write_buffer(&src, 0, &[1; 64])?;
    let t = tex(&d, TextureUsage::Sampled);
    let alias = t.clone();
    let other = tex(&d, TextureUsage::Sampled);
    assert_eq!(
        CommandBuffer::compile(
            &d,
            [
                Command::CopyToTexture {
                    src: src.clone(),
                    offset: 0,
                    dst: t.clone(),
                    pitch: 16,
                },
                Command::Transition(other),
            ]
        )
        .err(),
        Some(CommandError::Recording(RecordingError::NoPendingUpload))
    );
    assert_eq!(
        CommandBuffer::compile(&d, [Command::Transition(alias.clone())]).err(),
        Some(CommandError::Recording(RecordingError::NoPendingUpload))
    );
    let b = CommandBuffer::compile(
        &d,
        [
            Command::CopyToTexture {
                src: src.clone(),
                offset: 0,
                dst: alias.clone(),
                pitch: 16,
            },
            Command::Transition(t.clone()),
        ],
    )?;
    q.submit(b)?;
    assert_eq!(q.access(&t.inner), Access::Read);
    assert_eq!(
        CommandBuffer::compile(
            &d,
            [
                Command::CopyToTexture {
                    src: src.clone(),
                    offset: 0,
                    dst: t.clone(),
                    pitch: 16,
                },
                Command::CopyToTexture {
                    src: src.clone(),
                    offset: 0,
                    dst: alias.clone(),
                    pitch: 16,
                },
            ]
        )
        .err(),
        Some(CommandError::Recording(
            RecordingError::PreviousUploadNeedsBarrier
        ))
    );
    let a = CommandBuffer::compile(
        &d,
        [
            Command::CopyToTexture {
                src,
                offset: 0,
                dst: t.clone(),
                pitch: 16,
            },
            Command::Transition(alias),
        ],
    )?;
    q.submit(a)?;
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
    q.submit(CommandBuffer::compile(&d, [clear_pass(&color)])?)?;
    assert!(matches!(
        q.read_rgba(&color),
        Err(ReadbackError::Backend(_))
    ));
    assert_eq!(q.pending(), 0);
    assert_eq!(q.access(&color.inner), Access::Written);
    Ok(())
}

#[test]
fn readback_uninitialized_texture_returns_state_error() -> TestResult<()> {
    let (d, mut q, _) = model();
    let color = tex(&d, TextureUsage::Color);
    assert_eq!(
        q.read_rgba(&color).err(),
        Some(ReadbackError::Access(AccessError::ReadBeforeWrite))
    );
    assert_eq!(q.access(&color.inner), Access::Empty);
    Ok(())
}

#[test]
fn rejected_frame_keeps_the_previous_display_dependency() -> TestResult<()> {
    let (device, mut queue, driver) = model();
    let (mut presenter, display) = window(&device);
    let frame = presenter.acquire()?;
    let first = present_clear(&mut queue, &mut presenter, frame)?;
    driver.reject.set(true);
    let frame = presenter.acquire()?;
    assert!(matches!(
        present_clear(&mut queue, &mut presenter, frame),
        Err(PresentError::Submit(SubmitError::Backend(_)))
    ));
    assert_eq!(display.returned.get(), 2);
    assert_eq!(display.presented.get(), 1);
    assert_eq!(queue.pending(), 1);
    assert_eq!(presenter.close(), Err(CloseError::Lease(LeaseError::Busy)));
    first.wait()?;
    presenter.close()?;
    Ok(())
}
