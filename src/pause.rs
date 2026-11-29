//! Pausing a reply or run: the worker finishes the request or tool call in progress, then
//! waits here before the next one until resumed or stopped.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const POLL: Duration = Duration::from_millis(50);

/// Shared between the UI and a worker.
#[derive(Clone, Default)]
pub struct Pause(Arc<AtomicBool>);

impl Pause {
    pub fn set(&self, paused: bool) {
        self.0.store(paused, Ordering::Relaxed);
    }

    pub fn is_paused(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// Blocks while paused; a stop (`cancel`) ends the wait too.
    pub fn wait(&self, cancel: &AtomicBool) {
        while self.is_paused() && !cancel.load(Ordering::Relaxed) {
            thread::sleep(POLL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn waits_until(release: impl FnOnce(&Pause, &AtomicBool) + Send + 'static) {
        let pause = Pause::default();
        pause.set(true);
        let cancel = Arc::new(AtomicBool::new(false));
        let (worker_pause, worker_cancel) = (pause.clone(), cancel.clone());
        let started = Instant::now();
        let waiter = thread::spawn(move || worker_pause.wait(&worker_cancel));
        thread::sleep(Duration::from_millis(150));
        assert!(!waiter.is_finished(), "kept waiting while paused");
        release(&pause, &cancel);
        waiter.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn resuming_ends_the_wait() {
        waits_until(|pause, _| pause.set(false));
    }

    #[test]
    fn stopping_ends_the_wait() {
        waits_until(|_, cancel| cancel.store(true, Ordering::Relaxed));
    }

    #[test]
    fn not_paused_does_not_wait() {
        Pause::default().wait(&AtomicBool::new(false));
    }
}
