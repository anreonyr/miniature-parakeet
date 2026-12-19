use super::{
    lease::{Lease, LeaseError, SurfaceEvent},
    present, FrameEncoder, FrameRenderDesc, PresentError, Presenter,
};
use crate::{
    headless::{
        device::{Device, Format},
        resource::StateError,
        submit::SubmitError,
    },
    validation::{Validator, Window},
};
use std::rc::Rc;

#[test]
fn lease_transitions() {
    let idle = Lease::START;
    assert!(!idle.is_closed());
    assert_eq!(idle.successor(SurfaceEvent::Release), Ok(Lease::Idle));
    assert_eq!(
        idle.successor(SurfaceEvent::Close { gpu_done: false }),
        Err(LeaseError::Busy)
    );

    let acquired = idle.successor(SurfaceEvent::Acquire).unwrap();
    assert_eq!(
        acquired.successor(SurfaceEvent::Acquire),
        Err(LeaseError::Busy)
    );
    assert_eq!(
        acquired.successor(SurfaceEvent::Close { gpu_done: false }),
        Err(LeaseError::Busy)
    );
    assert_eq!(
        acquired.successor(SurfaceEvent::Close { gpu_done: true }),
        Err(LeaseError::Busy)
    );

    let released = acquired.successor(SurfaceEvent::Release).unwrap();
    assert_eq!(released, Lease::Idle);

    let closed = released
        .successor(SurfaceEvent::Close { gpu_done: true })
        .unwrap();
    assert!(closed.is_closed());
    assert_eq!(
        closed.successor(SurfaceEvent::Acquire),
        Err(LeaseError::Closed)
    );
    assert_eq!(closed.successor(SurfaceEvent::Release), Ok(Lease::Closed));
    assert_eq!(
        closed.successor(SurfaceEvent::Close { gpu_done: false }),
        Ok(Lease::Closed)
    );
}

#[test]
fn present_rejects_foreign_surface_and_releases_lease() {
    let (device, mut queue) = Device::pair(Rc::new(Validator::default()));
    let window_a = Rc::new(Window::default());
    let window_b = Rc::new(Window::default());
    let mut presenter_a = Presenter::new(
        device.clone(),
        Box::new(window_a.clone()),
        Format::Rgba8,
        (4, 4),
    );
    let mut presenter_b = Presenter::new(
        device.clone(),
        Box::new(window_b.clone()),
        Format::Rgba8,
        (4, 4),
    );

    let mut encoder = FrameEncoder::new(&device, presenter_a.acquire().unwrap());
    encoder
        .begin_render(FrameRenderDesc {
            depth: None,
            clear: [0.; 4],
        })
        .unwrap()
        .end();
    let frame_cmd = encoder.finish().unwrap();

    assert!(matches!(
        present(&mut queue, &mut presenter_b, frame_cmd),
        Err(PresentError::ForeignSurface)
    ));
    assert_eq!(queue.pending(), 0);
    assert_eq!(window_a.returned.get(), 1);
    assert_eq!(window_a.presented.get(), 0);
    assert_eq!(window_b.presented.get(), 0);

    // Presenter A's lease was released when the rejected FrameCommandBuffer dropped.
    drop(presenter_a.acquire().unwrap());
    assert!(presenter_a.close().is_ok());
    assert!(presenter_b.close().is_ok());
}

#[test]
fn present_display_error_returns_committed_completion() {
    let (device, mut queue) = Device::pair(Rc::new(Validator::default()));
    let window = Rc::new(Window::default());
    let mut presenter = Presenter::new(
        device.clone(),
        Box::new(window.clone()),
        Format::Rgba8,
        (4, 4),
    );

    let mut encoder = FrameEncoder::new(&device, presenter.acquire().unwrap());
    encoder
        .begin_render(FrameRenderDesc {
            depth: None,
            clear: [0.; 4],
        })
        .unwrap()
        .end();
    window.fail.set(true);
    let err = present(&mut queue, &mut presenter, encoder.finish().unwrap()).unwrap_err();
    match err {
        PresentError::Display { done, .. } => {
            assert_eq!(queue.pending(), 1);
            done.wait().unwrap();
            assert_eq!(queue.pending(), 0);
            presenter.close().unwrap();
        }
        other => panic!("expected Display error with completion, got {other:?}"),
    }
}

#[test]
fn frame_encoder_without_render_rejected_on_present() {
    let (device, mut queue) = Device::pair(Rc::new(Validator::default()));
    let window = Rc::new(Window::default());
    let mut presenter = Presenter::new(device.clone(), Box::new(window), Format::Rgba8, (4, 4));
    let encoder = FrameEncoder::new(&device, presenter.acquire().unwrap());
    let cmd = encoder.finish().unwrap();
    assert!(matches!(
        present(&mut queue, &mut presenter, cmd),
        Err(PresentError::Submit(SubmitError::State(
            StateError::PresentWithoutWrite
        )))
    ));
    assert_eq!(queue.pending(), 0);
    presenter.close().unwrap();
}
