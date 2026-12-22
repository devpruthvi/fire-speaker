//! A one-slot mailbox from the control thread to the real-time sink.
//!
//! Only the latest command matters: a new pipeline replaces any earlier one,
//! and stop clears it. Posting never blocks, and a command the sink hasn't
//! taken yet is replaced and freed on the posting thread. That matters
//! because the capture backend may not call the sink for a long time: PipeWire
//! pauses a passive stream while nothing plays.

use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};

pub enum Command<T> {
    Start(Box<T>),
    Stop,
}

pub struct Mailbox<T> {
    slot: AtomicPtr<T>,
}

/// Marks a pending stop. Never dereferenced or freed.
fn stop_marker<T>() -> *mut T {
    ptr::dangling_mut()
}

impl<T> Default for Mailbox<T> {
    fn default() -> Self {
        Self { slot: AtomicPtr::new(ptr::null_mut()) }
    }
}

impl<T> Mailbox<T> {
    /// Posts `command`, dropping a command that wasn't taken yet. Never blocks.
    pub fn post(&self, command: Command<T>) {
        let new = match command {
            Command::Start(value) => Box::into_raw(value),
            Command::Stop => stop_marker(),
        };
        let old = self.slot.swap(new, Ordering::AcqRel);
        Self::free(old);
    }

    /// Takes the pending command, if any. Lock- and allocation-free.
    pub fn take(&self) -> Option<Command<T>> {
        let p = self.slot.swap(ptr::null_mut(), Ordering::AcqRel);
        if p.is_null() {
            None
        } else if p == stop_marker() {
            Some(Command::Stop)
        } else {
            // SAFETY: non-null, non-marker pointers come from Box::into_raw in `post`,
            // and the swap hands each one out exactly once.
            Some(Command::Start(unsafe { Box::from_raw(p) }))
        }
    }

    fn free(p: *mut T) {
        if !p.is_null() && p != stop_marker() {
            // SAFETY: as in `take`; the swap removed it from the slot.
            drop(unsafe { Box::from_raw(p) });
        }
    }
}

impl<T> Drop for Mailbox<T> {
    fn drop(&mut self) {
        Self::free(*self.slot.get_mut());
    }
}

// SAFETY: the slot hands ownership of a Box<T> from one thread to another.
unsafe impl<T: Send> Send for Mailbox<T> {}
unsafe impl<T: Send> Sync for Mailbox<T> {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    struct Counted(Arc<AtomicUsize>);
    impl Drop for Counted {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn latest_command_wins_and_nothing_leaks() {
        let drops = Arc::new(AtomicUsize::new(0));
        let mailbox = Mailbox::default();
        assert!(mailbox.take().is_none());
        // Many posts while the sink isn't running must neither block nor leak.
        for _ in 0..100 {
            mailbox.post(Command::Start(Box::new(Counted(drops.clone()))));
            mailbox.post(Command::Stop);
        }
        assert_eq!(drops.load(Ordering::SeqCst), 100);
        assert!(matches!(mailbox.take(), Some(Command::Stop)));
        assert!(mailbox.take().is_none());

        mailbox.post(Command::Start(Box::new(Counted(drops.clone()))));
        assert!(matches!(mailbox.take(), Some(Command::Start(_))));
        assert_eq!(drops.load(Ordering::SeqCst), 101);

        mailbox.post(Command::Start(Box::new(Counted(drops.clone()))));
        drop(mailbox);
        assert_eq!(drops.load(Ordering::SeqCst), 102);
    }
}
