use super::{
    window::{Lookup, Window},
    Completion, Retained, Shared, Submission, TimelineError,
};
use crate::backend::{BackendError, Fence};
use std::{cell::Cell, rc::Rc};

#[derive(Default)]
struct StubFence {
    ready: Cell<bool>,
    fail_wait: Cell<bool>,
    retired: Cell<u32>,
}

impl Fence for StubFence {
    fn poll(&self) -> Result<bool, BackendError> {
        Ok(self.ready.get())
    }

    fn wait(&self) -> Result<(), BackendError> {
        if self.fail_wait.get() {
            return Err(BackendError::new("wait failed"));
        }
        self.ready.set(true);
        Ok(())
    }

    fn retire(&self, _resources: Retained) {
        self.retired.set(self.retired.get() + 1);
    }
}

struct ObserveOnDrop {
    shared: Rc<Shared>,
    serial: u64,
    observed: Rc<Cell<bool>>,
}

impl Drop for ObserveOnDrop {
    fn drop(&mut self) {
        let complete = self.shared.observe(self.serial, false).unwrap();
        self.observed.set(complete);
    }
}

fn enqueue(
    shared: &Rc<Shared>,
    fence: Rc<dyn Fence>,
    storage: Retained,
) -> Result<Completion, TimelineError> {
    let mut state = shared.state.borrow_mut();
    let serial = state.window.next_serial()?;
    state.window = state.window.push(serial);
    state.pending.push_back(Submission { fence, storage });
    Ok(Completion {
        shared: shared.clone(),
        serial,
    })
}

#[test]
fn window_lookup_and_successor() {
    let mut window = Window::default();
    assert_eq!(window.latest(), 0);
    assert_eq!(window.pending(), 0);
    assert_eq!(window.lookup(0), Lookup::Completed);
    assert_eq!(window.lookup(1), Lookup::Unknown);
    assert_eq!(window.uncompleted_serials(), None);

    let s1 = window.next_serial().unwrap();
    assert_eq!(s1, 1);
    window = window.push(s1);
    let s2 = window.next_serial().unwrap();
    assert_eq!(s2, 2);
    window = window.push(s2);

    assert_eq!(window.pending(), 2);
    assert_eq!(window.lookup(1), Lookup::Pending(0));
    assert_eq!(window.lookup(2), Lookup::Pending(1));
    assert_eq!(window.lookup(3), Lookup::Unknown);
    assert_eq!(
        window.uncompleted_serials().unwrap().collect::<Vec<_>>(),
        [1, 2]
    );

    let (next, retired) = window.complete(2);
    assert_eq!(retired, 2);
    assert_eq!(next.pending(), 0);
    assert_eq!(next.lookup(1), Lookup::Completed);
    assert_eq!(next.lookup(2), Lookup::Completed);
    assert_eq!(next.complete(1), (next, 0));
    assert_eq!(next.complete(99), (next, 0));
    assert_eq!(Window::default().complete(5), (Window::default(), 0));
}

#[test]
fn timeline_retires_prefix_and_handles_failure_and_reentrancy() -> Result<(), TimelineError> {
    let shared = Rc::new(Shared::default());
    let f1 = Rc::new(StubFence::default());
    let f2 = Rc::new(StubFence::default());
    let observed = Rc::new(Cell::new(false));
    let payload = Rc::new(ObserveOnDrop {
        shared: shared.clone(),
        serial: 1,
        observed: observed.clone(),
    });
    let c1 = enqueue(&shared, f1, Retained::new(vec![], Some(payload)))?;
    let c2 = enqueue(&shared, f2.clone(), Retained::new(vec![], None))?;
    assert_eq!(shared.state.borrow().window.pending(), 2);

    f2.fail_wait.set(true);
    assert!(matches!(c2.wait(), Err(TimelineError::Backend(_))));
    assert_eq!(shared.state.borrow().window.pending(), 2);
    assert!(!observed.get());

    f2.fail_wait.set(false);
    let latest = shared.state.borrow().window.latest();
    shared.observe(latest, true)?;
    assert_eq!(shared.state.borrow().window.pending(), 0);
    assert!(c1.is_complete()?);
    assert!(observed.get());

    let f3 = Rc::new(StubFence::default());
    f3.ready.set(true);
    let _c3 = enqueue(&shared, f3, Retained::new(vec![], None))?;
    let latest = shared.state.borrow().window.latest();
    shared.observe(latest, false)?;
    assert_eq!(shared.state.borrow().window.pending(), 0);

    let f4 = Rc::new(StubFence::default());
    f4.fail_wait.set(true);
    let _c4 = enqueue(&shared, f4.clone(), Retained::new(vec![], None))?;
    drop((c1, c2, _c3, _c4, shared));
    assert_eq!(f4.retired.get(), 1);
    Ok(())
}
