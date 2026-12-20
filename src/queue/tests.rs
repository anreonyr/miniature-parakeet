use std::rc::Rc;

#[test]
fn last_use_keeps_the_latest_receipt_until_success() -> Result<(), Box<dyn std::error::Error>> {
    use crate::{validation::Validator, CommandBuffer, Device, ForeignTimeline, LastUse};

    let driver = Rc::new(Validator::default());
    let (device, mut queue) = Device::pair(driver.clone());
    let (other, mut foreign) = Device::pair(driver.clone());
    let a = queue.submit(CommandBuffer::compile(&device, [])?)?;
    let b = queue.submit(CommandBuffer::compile(&device, [])?)?;
    let c = foreign.submit(CommandBuffer::compile(&other, [])?)?;

    let mut last = LastUse::default();
    assert!(last.poll()?);
    last.record(&b)?;
    last.record(&a)?;
    last.record(&b)?;
    assert_eq!(last.record(&c), Err(ForeignTimeline));
    a.wait()?;
    assert!(!last.poll()?);
    driver.wait_error.set(true);
    assert!(last.wait().is_err());
    assert!(!last.poll()?);
    driver.wait_error.set(false);
    last.wait()?;
    assert_eq!(queue.pending(), 0);
    assert!(!c.is_complete()?);
    last.record(&c)?;
    last.wait()?;
    assert_eq!(foreign.pending(), 0);
    Ok(())
}

#[test]
fn rejected_holds_drop_and_accepted_holds_move_to_the_timeline(
) -> Result<(), Box<dyn std::error::Error>> {
    use crate::{validation::Validator, CommandBuffer, Device, SubmitError};
    let driver = Rc::new(Validator::default());
    let (device, mut queue) = Device::pair(driver.clone());
    let storage = Rc::new(());
    let compile = || CommandBuffer::compile(&device, []);
    driver.reject.set(true);
    assert!(matches!(
        queue.submit_retained(compile()?, Some(storage.clone())),
        Err(SubmitError::Backend(_))
    ));
    assert_eq!(Rc::strong_count(&storage), 1);
    assert_eq!(queue.pending(), 0);
    driver.reject.set(false);
    let done = queue.submit_retained(compile()?, Some(storage.clone()))?;
    assert_eq!(Rc::strong_count(&storage), 2);
    driver.wait_error.set(true);
    assert!(done.wait().is_err());
    assert_eq!(Rc::strong_count(&storage), 2);
    driver.wait_error.set(false);
    done.wait()?;
    assert_eq!(Rc::strong_count(&storage), 1);
    Ok(())
}
