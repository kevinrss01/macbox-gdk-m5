//! A value many threads read, all the time, and few change.
//!
//! A plain reader-writer lock keeps one count of its readers, so threads that
//! only read still take turns on that count. Here each thread reads through one
//! of several locks, and a writer takes them all, in order.

use std::cell::{Cell, UnsafeCell};
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

const PARTS: usize = 16;

/// Padded to Apple Silicon's 128-byte cache line.
#[repr(align(128))]
struct Part(RwLock<()>);

pub(crate) struct ReadMostly<T> {
    parts: [Part; PARTS],
    value: UnsafeCell<T>,
}

// SAFETY: shared references to the value are only given with a part held shared,
// exclusive ones with every part held exclusively, as an `RwLock<T>` does.
unsafe impl<T: Send + Sync> Sync for ReadMostly<T> {}

pub(crate) struct ReadGuard<'a, T> {
    value: &'a T,
    _part: RwLockReadGuard<'a, ()>,
}

pub(crate) struct WriteGuard<'a, T> {
    value: &'a mut T,
    _parts: [RwLockWriteGuard<'a, ()>; PARTS],
}

impl<T> Deref for ReadGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.value
    }
}

impl<T> Deref for WriteGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.value
    }
}

impl<T> DerefMut for WriteGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.value
    }
}

/// A number of this thread's own, to pick one copy of something kept several times.
#[inline]
pub(crate) fn thread_number() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    thread_local! {
        static NUMBER: Cell<usize> = const { Cell::new(usize::MAX) };
    }
    NUMBER.with(|n| {
        if n.get() == usize::MAX {
            n.set(NEXT.fetch_add(1, Ordering::Relaxed));
        }
        n.get()
    })
}

impl<T> ReadMostly<T> {
    pub(crate) const fn new(value: T) -> Self {
        Self { parts: [const { Part(RwLock::new(())) }; PARTS], value: UnsafeCell::new(value) }
    }

    /// As with an `RwLock`, not while this thread holds it already.
    #[inline]
    pub(crate) fn read(&self) -> ReadGuard<'_, T> {
        let part = self.parts[thread_number() % PARTS].0.read().unwrap_or_else(|e| e.into_inner());
        // SAFETY: a writer needs this part too, so there is none until it is dropped.
        ReadGuard { value: unsafe { &*self.value.get() }, _part: part }
    }

    pub(crate) fn write(&self) -> WriteGuard<'_, T> {
        // In order, so two writers cannot each hold what the other waits for.
        let parts = std::array::from_fn(|i| self.parts[i].0.write().unwrap_or_else(|e| e.into_inner()));
        // SAFETY: every reader and writer holds a part, and all are ours.
        WriteGuard { value: unsafe { &mut *self.value.get() }, _parts: parts }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn a_writer_is_alone_and_readers_are_not() {
        // Every reader sees both halves of a write or neither.
        static LOCK: ReadMostly<(u64, u64)> = ReadMostly::new((0, 0));
        static WRITING: AtomicBool = AtomicBool::new(false);
        let first = LOCK.read();
        std::thread::scope(|s| {
            s.spawn(|| drop(LOCK.read())).join().expect("readers share it");
        });
        drop(first);
        std::thread::scope(|s| {
            for _ in 0..2 * PARTS {
                s.spawn(|| {
                    for _ in 0..200 {
                        let read = LOCK.read();
                        assert!(!WRITING.load(Ordering::SeqCst));
                        assert_eq!(read.0, read.1);
                    }
                });
            }
            for _ in 0..3 {
                s.spawn(|| {
                    for _ in 0..50 {
                        let mut write = LOCK.write();
                        assert!(!WRITING.swap(true, Ordering::SeqCst));
                        write.0 += 1;
                        std::thread::yield_now();
                        write.1 += 1;
                        WRITING.store(false, Ordering::SeqCst);
                    }
                });
            }
        });
        assert_eq!(*LOCK.read(), (150, 150));
    }

    #[test]
    fn a_thread_keeps_its_number() {
        let mine = thread_number();
        assert_eq!(thread_number(), mine);
        assert_ne!(std::thread::spawn(thread_number).join().unwrap(), mine);
    }
}
