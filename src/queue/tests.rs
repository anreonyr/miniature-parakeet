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

    let table = AccessTable::default();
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
    table.commit(transition);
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
    assert_eq!(table.get(&color), Empty);
    table.commit(transition);
    assert_eq!(table.get(&color), Written);

    let transition = table.prepare([(&color, &[(0, Action::Read)][..])]).unwrap();
    let dep = transition.dependencies()[0];
    assert_eq!((dep.from, dep.to), (Written, Read));
    drop(transition);
    assert_eq!(table.get(&color), Written);
}
