use super::{
    ir::RenderDesc,
    pass::{BufferSlot, PassError, PassState, PipelineSpec},
    CommandEncoder,
};
use crate::{
    headless::{
        device::{Device, Format, Slot, TextureDesc, TextureUsage},
        resource::Resource,
    },
    validation::Validator,
};
use std::rc::Rc;

fn make_resource() -> Resource {
    Resource::create(&Rc::new(()), Rc::new(()))
}

fn spec(color: Format, depth: bool, stride: u64, layout: &[Slot]) -> PipelineSpec {
    PipelineSpec {
        color,
        depth,
        stride,
        layout: layout.into(),
    }
}

#[test]
fn pass_state_pipeline_and_binding_transitions() -> Result<(), PassError> {
    let layout = [Slot::Uniform(16)];
    let uniform = make_resource();
    let vertices = make_resource();
    let indices = make_resource();
    let mut state = PassState::new(Format::Rgba8, false);

    assert_eq!(state.draw_reads(0).err(), Some(PassError::MissingPipeline));
    assert_eq!(
        state.bind_resources(&layout, vec![uniform.clone()]),
        Err(PassError::IncompatibleBindingLayout)
    );
    assert_eq!(
        state.bind_pipeline(spec(Format::Rgba8, true, 12, &[])),
        Err(PassError::AttachmentMismatch)
    );

    state.bind_pipeline(spec(Format::Rgba8, false, 12, &layout))?;
    assert_eq!(state.draw_reads(3).err(), Some(PassError::MissingBindings));
    assert_eq!(
        state.bind_resources(&[], vec![]),
        Err(PassError::IncompatibleBindingLayout)
    );
    // Failed bind leaves prior NeedsBindings state intact.
    assert_eq!(state.draw_reads(3).err(), Some(PassError::MissingBindings));

    state.bind_resources(&layout, vec![uniform.clone()])?;
    assert_eq!(state.draw_reads(3).err(), Some(PassError::VerticesTooShort));

    state.bind_vertices(BufferSlot {
        resource: vertices.clone(),
        size: 12,
    });
    assert_eq!(state.draw_reads(3).err(), Some(PassError::IndicesTooShort));

    state.bind_indices(BufferSlot {
        resource: indices.clone(),
        size: 8,
    });
    assert_eq!(state.draw_reads(5).err(), Some(PassError::IndicesTooShort));
    let reads = state.draw_reads(3)?;
    assert_eq!(reads.vertices.id(), vertices.id());
    assert_eq!(reads.indices.id(), indices.id());
    assert_eq!(reads.bindings.len(), 1);
    assert_eq!(reads.bindings[0].id(), uniform.id());

    // Rebinding a pipeline with a non-empty layout clears the previous bindings.
    state.bind_pipeline(spec(Format::Rgba8, false, 12, &layout))?;
    assert_eq!(state.draw_reads(3).err(), Some(PassError::MissingBindings));

    // Rebinding a pipeline with an empty layout transitions directly to Ready.
    state.bind_pipeline(spec(Format::Rgba8, false, 12, &[]))?;
    let reads = state.draw_reads(3)?;
    assert!(reads.bindings.is_empty());
    Ok(())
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
                color: &target,
                depth: None,
                clear: [0.; 4],
            })
            .unwrap();
    }
    encoder
        .begin_render(RenderDesc {
            color: &target,
            depth: None,
            clear: [1.; 4],
        })
        .unwrap()
        .end();
    encoder.finish().unwrap();
    assert_eq!(validator.operations.get(), 2);
}
