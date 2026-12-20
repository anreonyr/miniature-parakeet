use super::{present, PresentError, Presenter};
use crate::{
    command::{Command, CommandError, RenderPass},
    device::{Device, Format, TextureDesc, TextureUsage},
    queue::{Access, AccessError, SubmitError},
    validation::{Validator, Window},
};
use std::rc::Rc;

#[test]
fn present_rejects_foreign_presenter_and_releases_lease() {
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

    let frame = presenter_a.acquire().unwrap();
    assert!(matches!(
        present(&mut queue, &mut presenter_b, frame, |color| {
            vec![Command::Render(RenderPass {
                color,
                depth: None,
                clear: [0.; 4],
                draws: vec![],
            })]
        }),
        Err(PresentError::ForeignPresenter)
    ));
    assert_eq!(queue.pending(), 0);
    assert_eq!(window_a.returned.get(), 1);
    assert_eq!(window_a.presented.get(), 0);
    assert_eq!(window_b.presented.get(), 0);

    // Presenter A's lease was released when the rejected Frame dropped.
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

    let frame = presenter.acquire().unwrap();
    window.fail.set(true);
    let err = present(&mut queue, &mut presenter, frame, |color| {
        vec![Command::Render(RenderPass {
            color,
            depth: None,
            clear: [0.; 4],
            draws: vec![],
        })]
    })
    .unwrap_err();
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
fn present_without_render_rejected() {
    let (device, mut queue) = Device::pair(Rc::new(Validator::default()));
    let window = Rc::new(Window::default());
    let mut presenter = Presenter::new(device, Box::new(window), Format::Rgba8, (4, 4));
    let frame = presenter.acquire().unwrap();
    assert!(matches!(
        present(&mut queue, &mut presenter, frame, |_| vec![]),
        Err(PresentError::Submit(SubmitError::Access(
            AccessError::PresentWithoutWrite
        )))
    ));
    assert_eq!(queue.pending(), 0);
    presenter.close().unwrap();
}

#[test]
fn present_command_error_releases_lease() {
    let (device, mut queue) = Device::pair(Rc::new(Validator::default()));
    let window = Rc::new(Window::default());
    let mut presenter = Presenter::new(device, Box::new(window.clone()), Format::Rgba8, (4, 4));
    let frame = presenter.acquire().unwrap();
    let err = present(&mut queue, &mut presenter, frame, |color| {
        vec![Command::Render(RenderPass {
            color,
            depth: None,
            clear: [f64::NAN; 4],
            draws: vec![],
        })]
    })
    .unwrap_err();
    assert!(matches!(
        err,
        PresentError::Command(CommandError::InvalidClearColor)
    ));
    assert_eq!(queue.pending(), 0);
    assert_eq!(window.returned.get(), 1);
    assert_eq!(window.presented.get(), 0);
    presenter.close().unwrap();
}

#[test]
fn present_supports_offscreen_and_frame_passes_together() {
    let validator = Rc::new(Validator::default());
    let (device, mut queue) = Device::pair(validator.clone());
    let window = Rc::new(Window::default());
    let mut presenter = Presenter::new(device.clone(), Box::new(window), Format::Rgba8, (4, 4));
    let offscreen = device
        .create_texture(TextureDesc {
            width: 4,
            height: 4,
            format: Format::Rgba8,
            usage: TextureUsage::Color,
        })
        .unwrap();
    let frame = presenter.acquire().unwrap();
    let done = present(&mut queue, &mut presenter, frame, |color| {
        vec![
            Command::Render(RenderPass {
                color: (&offscreen).into(),
                depth: None,
                clear: [0.2, 0.4, 0.6, 1.0],
                draws: vec![],
            }),
            Command::Render(RenderPass {
                color,
                depth: None,
                clear: [0.0; 4],
                draws: vec![],
            }),
        ]
    })
    .unwrap();
    assert_eq!(queue.access(&offscreen.inner), Access::Written);
    let trace = validator.trace.borrow();
    assert!(trace
        .iter()
        .any(|dep| dep.id == offscreen.id() && dep.to == Access::Written));
    assert!(trace
        .iter()
        .any(|dep| dep.id != offscreen.id() && dep.to == Access::Presented));
    drop(trace);
    done.wait().unwrap();
    presenter.close().unwrap();
}
