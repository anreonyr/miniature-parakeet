use super::{Access::*, AccessError, Table};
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

    let mut table = Table::default();
    let transition = table.transition([]).unwrap();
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
    let mut table = Table::default();
    let first = Resource::new(&owner, Rc::new(()));
    let first_id = first.id();
    let transition = table
        .transition([(&first, &[(0, Action::WriteFull)][..])])
        .unwrap();
    transition.apply();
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
fn single_resource_transition_publishes_only_on_apply() {
    let owner = Rc::new(());
    let mut table = Table::default();
    let color = Resource::new(&owner, Rc::new(()));
    assert_eq!(
        table.transition([(&color, &[(0, Action::Read)][..])]).err(),
        Some(AccessError::ReadBeforeWrite)
    );
    let transition = table
        .transition([(&color, &[(0, Action::WriteFull)][..])])
        .unwrap();
    let dep = transition.dependencies()[0];
    assert_eq!((dep.from, dep.to), (Empty, Written));
    drop(transition);
    assert_eq!(table.get(&color), Empty);
    table
        .transition([(&color, &[(0, Action::WriteFull)][..])])
        .unwrap()
        .apply();
    assert_eq!(table.get(&color), Written);

    let transition = table
        .transition([(&color, &[(0, Action::Read)][..])])
        .unwrap();
    let dep = transition.dependencies()[0];
    assert_eq!((dep.from, dep.to), (Written, Read));
    drop(transition);
    assert_eq!(table.get(&color), Written);
}

#[test]
fn single_read_publishes_only_after_success() {
    let resource = Resource::new(&Rc::new(()), Rc::new(()));
    let mut table = Table::default();
    let uninitialized: Result<(), AccessError> =
        table.with_read(&resource, |_| panic!("read called on an empty entry"));
    assert_eq!(uninitialized, Err(AccessError::ReadBeforeWrite));
    table
        .transition([(&resource, &[(0, Action::WriteFull)][..])])
        .unwrap()
        .apply();

    let failure: Result<(), crate::ReadbackError> = table.with_read(&resource, |_| {
        Err(crate::BackendError::new("read failed").into())
    });
    assert!(matches!(failure, Err(crate::ReadbackError::Backend(_))));
    assert_eq!(table.get(&resource), Written);

    for expected in [Written, Read] {
        let output: Result<_, AccessError> =
            table.with_read(&resource, |dep| Ok((dep.from, dep.to)));
        assert_eq!(output, Ok((expected, Read)));
        assert_eq!(table.get(&resource), Read);
    }
}

#[test]
fn batch_validates_all_entries_and_orders_dependencies_before_publication() {
    let device = Rc::new(());
    let a = Resource::new(&device, Rc::new(()));
    let b = Resource::new(&device, Rc::new(()));
    let held = Resource::new(&device, Rc::new(()));
    let mut table = Table::default();
    let first = [(1, Action::WriteFull), (3, Action::Read)];
    assert_eq!(
        table
            .transition([(&a, first.as_slice()), (&b, &[(2, Action::Read)][..]),])
            .err(),
        Some(AccessError::ReadBeforeWrite)
    );
    assert_eq!(table.len(), 0);

    let transition = table
        .transition([
            (&a, first.as_slice()),
            (&b, &[(2, Action::WriteFull)][..]),
            (&held, &[][..]),
        ])
        .unwrap();
    let actual = transition
        .dependencies()
        .iter()
        .map(|dep| (dep.op, dep.id, dep.from, dep.to))
        .collect::<Vec<_>>();
    assert_eq!(
        actual,
        [
            (1, a.id(), Empty, Written),
            (2, b.id(), Empty, Written),
            (3, a.id(), Written, Read),
        ]
    );
    transition.apply();
    assert_eq!(table.get(&a), Read);
    assert_eq!(table.get(&b), Written);
    assert_eq!(table.get(&held), Empty);
    assert_eq!(table.len(), 2);
}
