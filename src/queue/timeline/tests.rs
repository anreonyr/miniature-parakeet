use super::{
    window::{Lookup, Window},
    Completion, Retained, Shared, Timeline, TimelineError,
};
use crate::backend::{BackendError, Fence};
use std::{cell::Cell, rc::Rc};

#[derive(Default)]
struct StubFence {
    ready: Cell<bool>,
    fail_wait: Cell<bool>,
    fail_poll: Cell<bool>,
    retired: Cell<u32>,
}

impl Fence for StubFence {
    fn poll(&self) -> Result<bool, BackendError> {
        if self.fail_poll.get() {
            return Err(BackendError::new("poll failed"));
        }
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
        let complete = self.shared.poll(self.serial).unwrap();
        self.observed.set(complete);
    }
}

fn enqueue(
    timeline: &mut Timeline,
    fence: Rc<dyn Fence>,
    storage: Retained,
) -> Result<Completion, TimelineError> {
    Ok(timeline.reserve()?.publish(fence, storage))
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
    let mut timeline = Timeline::default();
    let f1 = Rc::new(StubFence::default());
    let f2 = Rc::new(StubFence::default());
    let observed = Rc::new(Cell::new(false));
    let payload = Rc::new(ObserveOnDrop {
        shared: timeline.0.clone(),
        serial: 1,
        observed: observed.clone(),
    });
    let c1 = enqueue(&mut timeline, f1, Retained::new(vec![], Some(payload)))?;
    let c2 = enqueue(&mut timeline, f2.clone(), Retained::new(vec![], None))?;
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
    let _c3 = enqueue(&mut timeline, f3, Retained::new(vec![], None))?;
    timeline.collect()?;
    assert_eq!(timeline.pending(), 0);

    let f4 = Rc::new(StubFence::default());
    f4.fail_wait.set(true);
    let _c4 = enqueue(&mut timeline, f4.clone(), Retained::new(vec![], None))?;
    drop((c1, c2, _c3, _c4, timeline));
    assert_eq!(f4.retired.get(), 1);
    Ok(())
}

#[test]
fn unpublished_position_consumes_no_serial_and_does_not_freeze_retirement(
) -> Result<(), TimelineError> {
    let mut timeline = Timeline::default();
    let first = enqueue(
        &mut timeline,
        Rc::new(StubFence::default()),
        Retained::new(vec![], None),
    )?;
    {
        let _unused = timeline.reserve()?;
    }
    let position = timeline.reserve()?;
    first.wait()?;
    let second = position.publish(Rc::new(StubFence::default()), Retained::new(vec![], None));
    assert_eq!(second.serial, 2);
    assert_eq!(timeline.pending(), 1);
    assert!(first.is_complete()?);
    assert!(!second.is_complete()?);
    second.wait()?;
    assert_eq!(timeline.pending(), 0);
    Ok(())
}

#[derive(Default)]
struct ReentrantFence(Cell<Option<Completion>>);

impl Fence for ReentrantFence {
    fn poll(&self) -> Result<bool, BackendError> {
        // A callback completes a later submission before returning the stale sample.
        self.0.take().unwrap().wait().unwrap();
        Ok(false)
    }

    fn wait(&self) -> Result<(), BackendError> {
        Ok(())
    }
    fn retire(&self, _: Retained) {
        unreachable!()
    }
}

#[test]
fn nested_completion_takes_precedence_over_stale_poll() -> Result<(), TimelineError> {
    let mut timeline = Timeline::default();
    let callback = Rc::new(ReentrantFence::default());
    let first = enqueue(&mut timeline, callback.clone(), Retained::new(vec![], None))?;
    let second = enqueue(
        &mut timeline,
        Rc::new(StubFence::default()),
        Retained::new(vec![], None),
    )?;
    callback.0.set(Some(second));
    assert!(first.is_complete()?);
    assert_eq!(timeline.pending(), 0);
    Ok(())
}

#[test]
fn failed_poll_preserves_both_observers() -> Result<(), TimelineError> {
    let mut timeline = Timeline::default();
    let fence = Rc::new(StubFence::default());
    let done = enqueue(&mut timeline, fence.clone(), Retained::new(vec![], None))?;
    let mut display = crate::LastUse::from(done.clone());
    let mut slot = crate::LastUse::from(done);
    fence.fail_poll.set(true);
    assert!(matches!(display.poll(), Err(TimelineError::Backend(_))));
    fence.fail_poll.set(false);
    assert!(!display.poll()?);
    assert_eq!(timeline.pending(), 1);
    slot.wait()?;
    assert!(display.poll()?);
    assert_eq!(timeline.pending(), 0);
    Ok(())
}
