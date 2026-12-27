use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Why the work of a call ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Cancelled,
    TimedOut,
}

impl fmt::Display for End {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            End::Cancelled => "context canceled",
            End::TimedOut => "context deadline exceeded",
        })
    }
}

impl std::error::Error for End {}

/// How long the work of a call may take. A clone is the same context, and the functions `with_...` make one that also ends with this one.
#[derive(Clone, Debug)]
pub struct Ctx(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    parent: Option<Ctx>,
    cancelled: AtomicBool,
    /// The interrupt key of the terminal ends this context.
    interrupts: bool,
    limit: Option<Mutex<Limit>>,
}

#[derive(Debug)]
struct Limit {
    /// What was left at the time `since`.
    left: Duration,
    since: Instant,
    /// The questions to a person that are open now. The time stands still for them.
    waits: u32,
    pauses: bool,
}

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

/// How often a wait looks for the end of its context.
const TICK: Duration = Duration::from_millis(20);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Ctx {
    fn make(parent: Option<Ctx>, interrupts: bool, limit: Option<Limit>) -> Ctx {
        Ctx(Arc::new(Inner { parent, cancelled: AtomicBool::new(false), interrupts, limit: limit.map(Mutex::new) }))
    }

    /// A context without an end.
    pub fn background() -> Ctx {
        Ctx::make(None, false, None)
    }

    /// The context of a program: the interrupt key ends it.
    pub fn of_program() -> Ctx {
        extern "C" fn note(_: libc::c_int) {
            INTERRUPTED.store(true, Ordering::SeqCst);
        }
        // SAFETY: the handler only stores a flag.
        unsafe { libc::signal(libc::SIGINT, note as extern "C" fn(libc::c_int) as libc::sighandler_t) };
        Ctx::make(None, true, None)
    }

    /// A context that also ends with [`Ctx::cancel`].
    pub fn with_cancel(&self) -> Ctx {
        Ctx::make(Some(self.clone()), false, None)
    }

    /// A context that also ends after a time.
    pub fn with_timeout(&self, d: Duration) -> Ctx {
        Ctx::make(Some(self.clone()), false, Some(Limit { left: d, since: Instant::now(), waits: 0, pauses: false }))
    }

    /// Like [`Ctx::with_timeout`], but the time in which [`crate::apply`] waits for the answer of a person does not count. So a short limit
    /// for the calls to a service gives a person as long as the plan lives.
    pub fn with_limit(&self, d: Duration) -> Ctx {
        Ctx::make(Some(self.clone()), false, Some(Limit { left: d, since: Instant::now(), waits: 0, pauses: true }))
    }

    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::SeqCst);
    }

    /// Says if the work must stop.
    pub fn end(&self) -> Option<End> {
        let me = &self.0;
        if me.cancelled.load(Ordering::SeqCst) || me.interrupts && INTERRUPTED.load(Ordering::SeqCst) {
            return Some(End::Cancelled);
        }
        if me.limit.as_ref().and_then(|l| lock(l).rest()).is_some_and(|d| d.is_zero()) {
            return Some(End::TimedOut);
        }
        me.parent.as_ref().and_then(Ctx::end)
    }

    pub fn check(&self) -> Result<(), End> {
        self.end().map_or(Ok(()), Err)
    }

    /// The time that is left, or None without a limit.
    pub fn left(&self) -> Option<Duration> {
        let own = self.0.limit.as_ref().and_then(|l| lock(l).rest());
        let above = self.0.parent.as_ref().and_then(Ctx::left);
        match (own, above) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Stops the time of every limit until the result is dropped.
    pub fn pause(&self) -> Pause {
        let mut at = Some(self);
        while let Some(c) = at {
            if let Some(l) = &c.0.limit {
                let mut l = lock(l);
                if l.pauses {
                    if l.waits == 0 {
                        l.left = l.left.saturating_sub(l.since.elapsed());
                    }
                    l.waits += 1;
                }
            }
            at = c.0.parent.as_ref();
        }
        Pause(self.clone())
    }

    /// Waits for a message. None means that the other side is gone.
    pub fn receive<T>(&self, from: &Receiver<T>) -> Result<Option<T>, End> {
        loop {
            match from.recv_timeout(self.left().map_or(TICK, |d| d.min(TICK))) {
                Ok(v) => return Ok(Some(v)),
                Err(RecvTimeoutError::Disconnected) => return Ok(None),
                Err(RecvTimeoutError::Timeout) => self.check()?,
            }
        }
    }
}

impl Limit {
    fn rest(&self) -> Option<Duration> {
        if self.waits > 0 {
            // The time stands still, and a limit that has already ended stays so.
            return self.left.is_zero().then_some(Duration::ZERO);
        }
        Some(self.left.saturating_sub(self.since.elapsed()))
    }
}

/// While it lives, the time of the limits stands still.
pub struct Pause(Ctx);

impl Drop for Pause {
    fn drop(&mut self) {
        let mut at = Some(&self.0);
        while let Some(c) = at {
            if let Some(l) = &c.0.limit {
                let mut l = lock(l);
                if l.pauses {
                    l.waits -= 1;
                    if l.waits == 0 {
                        l.since = Instant::now();
                    }
                }
            }
            at = c.0.parent.as_ref();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread::sleep;

    const STEP: Duration = Duration::from_millis(60);

    #[test]
    fn ends() {
        let parent = Ctx::background().with_cancel();
        let short = parent.with_limit(STEP);
        let long = parent.with_timeout(STEP * 1000);
        let child = short.with_cancel();
        assert_eq!((short.end(), long.end()), (None, None));
        sleep(STEP * 2);
        assert_eq!((short.end(), child.end(), long.end()), (Some(End::TimedOut), Some(End::TimedOut), None));
        parent.cancel();
        assert_eq!(long.end(), Some(End::Cancelled));
    }

    #[test]
    fn the_limit_waits_for_every_question() {
        let outer = Ctx::background().with_limit(STEP);
        let inner = outer.with_limit(STEP);
        let (a, b) = (inner.pause(), inner.pause());
        sleep(STEP * 2);
        drop(a);
        sleep(STEP * 2);
        assert_eq!(inner.end(), None);
        drop(b);
        assert_eq!(inner.end(), None);
        sleep(STEP * 2);
        assert_eq!(inner.end(), Some(End::TimedOut));
    }
}
