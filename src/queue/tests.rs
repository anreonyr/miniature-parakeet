use super::{
    timeline::{Completion, Retained, Timeline, TimelineError},
    window::{Lookup, Window},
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
    timeline: Rc<Timeline>,
    serial: u64,
    observed: Rc<Cell<bool>>,
}

impl Drop for ObserveOnDrop {
    fn drop(&mut self) {
        let complete = self.timeline.observe(self.serial, false).unwrap();
        self.observed.set(complete);
    }
}

#[test]
fn window_lookup_and_successor() {
    let mut window = Window::default();
    assert_eq!(window.latest(), 0);
    assert_eq!(window.pending(), 0);
    assert_eq!(window.lookup(0), Lookup::Completed);
    assert_eq!(window.lookup(1), Lookup::Unknown);
    assert_eq!(window.uncompleted_serials(), None);

    let pending1 = window.plan_submit().unwrap();
    let (next, s1) = window.commit_submit(pending1);
    assert_eq!(s1, 1);
    window = next;
    let pending2 = window.plan_submit().unwrap();
    let (next, s2) = window.commit_submit(pending2);
    assert_eq!(s2, 2);
    window = next;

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
    let timeline = Rc::new(Timeline::default());
    let f1 = Rc::new(StubFence::default());
    let f2 = Rc::new(StubFence::default());
    let observed = Rc::new(Cell::new(false));
    let payload = Rc::new(ObserveOnDrop {
        timeline: timeline.clone(),
        serial: 1,
        observed: observed.clone(),
    });
    let p1 = timeline.plan_submit()?;
    let s1 = timeline.commit_submit(p1, f1.clone(), Retained::new(vec![], Some(payload)));
    let c1 = Completion::new(timeline.clone(), s1);
    let p2 = timeline.plan_submit()?;
    let s2 = timeline.commit_submit(p2, f2.clone(), Retained::new(vec![], None));
    let c2 = Completion::new(timeline.clone(), s2);
    assert_eq!(timeline.pending(), 2);

    f2.fail_wait.set(true);
    assert!(matches!(c2.wait(), Err(TimelineError::Backend(_))));
    assert_eq!(timeline.pending(), 2);
    assert!(!observed.get());

    f2.fail_wait.set(false);
    timeline.drain()?;
    assert_eq!(timeline.pending(), 0);
    assert!(c1.is_complete()?);
    assert!(observed.get());

    let f3 = Rc::new(StubFence::default());
    f3.ready.set(true);
    let p3 = timeline.plan_submit()?;
    let s3 = timeline.commit_submit(p3, f3, Retained::new(vec![], None));
    let _c3 = Completion::new(timeline.clone(), s3);
    timeline.collect()?;
    assert_eq!(timeline.pending(), 0);

    let f4 = Rc::new(StubFence::default());
    f4.fail_wait.set(true);
    let p4 = timeline.plan_submit()?;
    let s4 = timeline.commit_submit(p4, f4.clone(), Retained::new(vec![], None));
    let _c4 = Completion::new(timeline.clone(), s4);
    drop((c1, c2, _c3, _c4, timeline));
    assert_eq!(f4.retired.get(), 1);
    Ok(())
}
