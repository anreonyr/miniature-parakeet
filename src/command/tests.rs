use super::{
    ir::RenderDesc,
    trace::{RecordingError, RecordingEvent, Trace},
    CommandEncoder,
};
use crate::{
    device::{Device, Format, TextureDesc, TextureUsage},
    resource::{Action, Resource},
    validation::Validator,
};
use std::rc::Rc;

fn make_resource() -> Resource {
    Resource::new(&Rc::new(()), Rc::new(()))
}

#[test]
fn render_pass_drop_commits_and_restores_encoder() {
    let validator = Rc::new(Validator::default());
    let (device, _queue) = Device::pair(validator.clone());
    let target = device
        .create_texture(TextureDesc {
            width: 4,
            height: 4,
            format: Format::Rgba8,
            usage: TextureUsage::Color,
        })
        .unwrap();
    let mut encoder = CommandEncoder::new(&device);
    {
        let _pass = encoder
            .begin_render(RenderDesc {
                color: (&target).into(),
                depth: None,
                clear: [0.; 4],
            })
            .unwrap();
    }
    encoder
        .begin_render(RenderDesc {
            color: (&target).into(),
            depth: None,
            clear: [1.; 4],
        })
        .unwrap()
        .end();
    encoder.finish().unwrap();
    assert_eq!(validator.operations.get(), 2);
}

#[test]
fn partial_draw_is_not_recorded() -> Result<(), RecordingError> {
    let (src, vertices, indices) = (make_resource(), make_resource(), make_resource());
    let mut recording = Trace::default();
    recording.record(
        0,
        [
            (&indices, RecordingEvent::Upload),
            (&src, RecordingEvent::Use(Action::Read)),
        ],
    )?;
    assert_eq!(
        recording.record(
            1,
            [
                (&vertices, RecordingEvent::Use(Action::Read)),
                (&indices, RecordingEvent::Use(Action::Read)),
            ],
        ),
        Err(RecordingError::MissingBarrierBeforeUse)
    );
    recording.record(2, [(&indices, RecordingEvent::Barrier)])?;
    recording.finish()?;
    assert!(!recording
        .entries()
        .any(|(resource, actions)| resource.id() == vertices.id() && !actions.is_empty()));
    Ok(())
}

#[test]
fn record_handles_duplicate_reads_and_commutative_conflicts() -> Result<(), RecordingError> {
    let tex = make_resource();
    let buf = make_resource();
    let mut recording = Trace::default();
    recording.record(
        0,
        [
            (&tex, RecordingEvent::Use(Action::Read)),
            (&tex, RecordingEvent::Use(Action::Read)),
        ],
    )?;
    assert_eq!(
        recording.record(
            1,
            [
                (&buf, RecordingEvent::Use(Action::Read)),
                (&buf, RecordingEvent::Upload),
            ],
        ),
        Err(RecordingError::ConflictingUse)
    );
    assert_eq!(
        recording.record(
            1,
            [
                (&buf, RecordingEvent::Upload),
                (&buf, RecordingEvent::Use(Action::Read)),
            ],
        ),
        Err(RecordingError::ConflictingUse)
    );
    recording.finish()?;
    let actions: Vec<_> = recording
        .entries()
        .flat_map(|(r, list)| {
            list.iter()
                .copied()
                .map(move |(op, action)| (r.id(), op, action))
        })
        .collect();
    assert_eq!(actions, [(tex.id(), 0, Action::Read)]);
    Ok(())
}
