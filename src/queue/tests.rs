use super::access::{Access::*, AccessError, AccessTable};
use crate::resource::{Action, Resource};
use std::rc::Rc;

#[test]
fn identity_belongs_to_the_logical_record() {
    let owner = Rc::new(());
    let native = Rc::new(());
    let first = Resource::new(&owner, native.clone());
    let second = Resource::new(&owner, native.clone());
    assert_eq!(first.id(), first.clone().id());
    assert_ne!(first.id(), second.id());

    let mut table = AccessTable::default();
    let transition = table.prepare([]).unwrap();
    assert!(transition.dependencies().is_empty());

    let weak = Rc::downgrade(&native);
    let alias = first.clone();
    drop((first, second, native));
    assert!(weak.upgrade().is_some());
    drop(alias);
    assert!(weak.upgrade().is_none());
}

#[test]
fn access_table_prunes_dropped_resources_and_avoids_id_reuse() {
    let owner = Rc::new(());
    let mut table = AccessTable::default();
    let first = Resource::new(&owner, Rc::new(()));
    let first_id = first.id();
    let transition = table
        .prepare([(&first, &[(0, Action::WriteFull)][..])])
        .unwrap();
    transition.commit();
    assert_eq!(table.get(&first), Written);
    assert_eq!(table.len(), 1);

    drop(first);
    table.prune();
    assert_eq!(table.len(), 0);

    let second = Resource::new(&owner, Rc::new(()));
    assert_ne!(second.id(), first_id);
    assert_eq!(table.get(&second), Empty);
}

#[test]
fn single_resource_transition_publishes_only_on_commit() {
    let owner = Rc::new(());
    let mut table = AccessTable::default();
    let color = Resource::new(&owner, Rc::new(()));
    assert_eq!(
        table.prepare([(&color, &[(0, Action::Read)][..])]).err(),
        Some(AccessError::ReadBeforeWrite)
    );
    let transition = table
        .prepare([(&color, &[(0, Action::WriteFull)][..])])
        .unwrap();
    let dep = transition.dependencies()[0];
    assert_eq!((dep.from, dep.to), (Empty, Written));
    drop(transition);
    assert_eq!(table.get(&color), Empty);
    table
        .prepare([(&color, &[(0, Action::WriteFull)][..])])
        .unwrap()
        .commit();
    assert_eq!(table.get(&color), Written);

    let transition = table.prepare([(&color, &[(0, Action::Read)][..])]).unwrap();
    let dep = transition.dependencies()[0];
    assert_eq!((dep.from, dep.to), (Written, Read));
    drop(transition);
    assert_eq!(table.get(&color), Written);
}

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
