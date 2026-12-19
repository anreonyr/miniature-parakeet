use super::access::{Access::*, AccessError, AccessTable};
use crate::{
    command::Trace,
    resource::{Action, Resource},
};
use std::rc::Rc;

#[test]
fn identity_belongs_to_the_logical_record() {
    let owner = Rc::new(());
    let native = Rc::new(());
    let first = Resource::new(&owner, native.clone());
    let second = Resource::new(&owner, native.clone());
    assert_eq!(first.id(), first.clone().id());
    assert_ne!(first.id(), second.id());

    let table = AccessTable::default();
    let plan = table.plan(&Trace::default()).unwrap();
    assert!(plan.dependencies().is_empty());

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
    let (_, plan) = table.plan_single(&first, 0, Action::WriteFull).unwrap();
    table.commit(plan);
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
        table.plan_single(&color, 0, Action::Read).err(),
        Some(AccessError::ReadBeforeWrite)
    );
    let (dep, plan) = table.plan_single(&color, 0, Action::WriteFull).unwrap();
    assert_eq!((dep.from, dep.to), (Empty, Written));
    assert_eq!(table.get(&color), Empty);
    table.commit(plan);
    assert_eq!(table.get(&color), Written);

    let (dep, plan) = table.plan_single(&color, 0, Action::Read).unwrap();
    assert_eq!((dep.from, dep.to), (Written, Read));
    drop(plan);
    assert_eq!(table.get(&color), Written);
}
