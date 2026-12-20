use super::{Completion, Retained, Timeline, TimelineError, WindowError};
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
    receipt: Cell<Option<Completion>>,
    observed: Rc<Cell<bool>>,
}

impl Drop for ObserveOnDrop {
    fn drop(&mut self) {
        let complete = self.receipt.take().unwrap().is_complete().unwrap();
        self.observed.set(complete);
    }
}

fn enqueue(
    timeline: &mut Timeline,
    fence: Rc<dyn Fence>,
    storage: Retained,
) -> Result<Completion, TimelineError> {
    let publish = timeline.reserve()?;
    Ok(publish(fence, storage))
}

#[test]
fn prefix_lookup_and_retirement() -> Result<(), TimelineError> {
    let mut timeline = Timeline::default();
    assert_eq!(timeline.outstanding(), None);
    assert!(timeline.observers().poll(0)?);
    assert!(matches!(
        timeline.observers().poll(1),
        Err(TimelineError::Window(WindowError::UnknownSubmission))
    ));
    let first = enqueue(
        &mut timeline,
        Rc::new(StubFence::default()),
        Retained::new(vec![], None),
    )?;
    let second = enqueue(
        &mut timeline,
        Rc::new(StubFence::default()),
        Retained::new(vec![], None),
    )?;
    assert_eq!(timeline.outstanding(), Some(1..=2));
    assert!(!first.is_complete()?);
    assert!(!second.is_complete()?);
    first.wait()?;
    assert_eq!(timeline.outstanding(), Some(2..=2));
    assert!(first.is_complete()?);
    assert!(!second.is_complete()?);
    second.wait()?;
    second.wait()?;
    assert_eq!(timeline.outstanding(), None);
    assert_eq!(timeline.pending(), 0);
    Ok(())
}

#[test]
fn timeline_retires_prefix_and_handles_failure_and_reentrancy() -> Result<(), TimelineError> {
    let mut timeline = Timeline::default();
    let f1 = Rc::new(StubFence::default());
    let f2 = Rc::new(StubFence::default());
    let observed = Rc::new(Cell::new(false));
    let payload = Rc::new(ObserveOnDrop {
        receipt: Cell::default(),
        observed: observed.clone(),
    });
    let c1 = enqueue(
        &mut timeline,
        f1,
        Retained::new(vec![], Some(payload.clone())),
    )?;
    payload.receipt.set(Some(c1.clone()));
    drop(payload);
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
fn unused_append_preserves_serial_and_allows_retirement() -> Result<(), TimelineError> {
    let mut timeline = Timeline::default();
    let first = enqueue(
        &mut timeline,
        Rc::new(StubFence::default()),
        Retained::new(vec![], None),
    )?;
    {
        let _unused = timeline.reserve()?;
    }
    let publish = timeline.reserve()?;
    first.wait()?;
    let second = publish(Rc::new(StubFence::default()), Retained::new(vec![], None));
    assert_eq!(timeline.outstanding(), Some(2..=2));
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

#[test]
fn exhausted_serial_stays_exhausted_after_retirement() -> Result<(), TimelineError> {
    let mut timeline = Timeline::at(u64::MAX - 1);
    let last = enqueue(
        &mut timeline,
        Rc::new(StubFence::default()),
        Retained::new(vec![], None),
    )?;
    assert_eq!(timeline.outstanding(), Some(u64::MAX..=u64::MAX));
    assert!(matches!(
        timeline.reserve(),
        Err(WindowError::CounterExhausted)
    ));
    assert_eq!(timeline.pending(), 1);
    last.wait()?;
    assert_eq!(timeline.outstanding(), None);
    assert!(matches!(
        timeline.reserve(),
        Err(WindowError::CounterExhausted)
    ));
    Ok(())
}

#[test]
fn collect_retires_only_the_completed_prefix() -> Result<(), TimelineError> {
    let mut timeline = Timeline::default();
    let ready = Rc::new(StubFence::default());
    let first = enqueue(&mut timeline, ready.clone(), Retained::new(vec![], None))?;
    let later = enqueue(
        &mut timeline,
        Rc::new(StubFence::default()),
        Retained::new(vec![], None),
    )?;
    ready.ready.set(true);
    timeline.collect()?;
    assert!(first.is_complete()?);
    assert!(!later.is_complete()?);
    assert_eq!(timeline.outstanding(), Some(2..=2));
    timeline.drain()?;
    assert!(later.is_complete()?);
    Ok(())
}
