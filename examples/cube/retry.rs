//! Observable retry behavior, independent of the slot representation.
use super::*;
use gpu::{
    backend::{Display, Image},
    validation::Validator,
};
use std::rc::Rc;

struct Scene {
    device: Device<Validator>,
    queue: Queue<Validator>,
    driver: Rc<Validator>,
    cube: Cube<Validator>,
    color: Texture<Validator>,
}

impl Scene {
    fn new() -> AppResult<Self> {
        let driver = Rc::new(Validator::default());
        let (device, mut queue) = Device::pair(driver.clone());
        let cube = Cube::new(&device, &mut queue, (64, 64), Format::Rgba8)?;
        let color = device.create_texture(TextureDesc {
            width: 64,
            height: 64,
            format: Format::Rgba8,
            usage: TextureUsage::Color,
        })?;
        Ok(Self {
            device,
            queue,
            driver,
            cube,
            color,
        })
    }

    fn draw(&mut self) -> AppResult<()> {
        self.cube
            .render_offscreen(&self.device, &mut self.queue, &self.color, 0.0)
    }
}

#[test]
fn failed_wait_keeps_the_same_slot_busy() -> AppResult<()> {
    let mut scene = Scene::new()?;
    scene.draw()?;
    scene.draw()?;
    scene.driver.wait_error.set(true);
    assert!(scene.draw().is_err());
    assert!(scene.draw().is_err());
    assert_eq!(scene.queue.pending(), 4);
    scene.driver.wait_error.set(false);
    scene.draw()?;
    assert_eq!(scene.queue.pending(), 4);
    Ok(())
}

#[test]
fn invalid_pass_keeps_the_accepted_uniform_write() -> AppResult<()> {
    let mut scene = Scene::new()?;
    let wrong_size = scene.device.create_texture(TextureDesc {
        width: 32,
        height: 64,
        format: Format::Rgba8,
        usage: TextureUsage::Color,
    })?;
    assert!(scene
        .cube
        .render_offscreen(&scene.device, &mut scene.queue, &wrong_size, 0.0)
        .is_err());
    assert_eq!(scene.queue.pending(), 1);
    scene.driver.wait_error.set(true);
    assert!(scene.draw().is_err());
    assert_eq!(scene.queue.pending(), 1);
    scene.driver.wait_error.set(false);
    scene.draw()?;
    assert_eq!(scene.queue.pending(), 2);
    Ok(())
}

struct BrokenDisplay;
impl Display<Validator> for BrokenDisplay {
    fn acquire(&self) -> Result<((), Box<dyn Image>), DisplayError> {
        Ok(((), Box::new(Self)))
    }
    fn close(&self) -> Result<(), DisplayError> {
        Ok(())
    }
}
impl Image for BrokenDisplay {
    fn present(self: Box<Self>) -> Result<(), DisplayError> {
        Err(DisplayError::Failed("injected failure".into()))
    }
}

#[test]
fn presentation_error_tracks_the_frame_but_not_later_work() -> AppResult<()> {
    let mut scene = Scene::new()?;
    let mut presenter = Presenter::new(
        scene.device.clone(),
        Box::new(BrokenDisplay),
        Format::Rgba8,
        (64, 64),
    );
    let err = scene
        .cube
        .render_frame(&mut scene.queue, &mut presenter, 0.0)
        .unwrap_err();
    assert!(matches!(
        err.downcast_ref::<PresentError>(),
        Some(PresentError::Display { .. })
    ));
    assert_eq!(scene.queue.pending(), 2);
    assert_eq!(presenter.close(), Err(CloseError::Lease(LeaseError::Busy)));

    let other = scene.device.create_buffer(BufferDesc {
        usage: BufferUsage::Uniform,
        size: 4,
    })?;
    let later = scene.queue.write_buffer(&other, 0, &[0; 4])?;
    scene.draw()?;
    // Only the previous write and frame have retired. The unrelated write and new pair remain.
    assert_eq!(scene.queue.pending(), 3);
    assert!(!later.is_complete()?);
    presenter.close()?;
    Ok(())
}
