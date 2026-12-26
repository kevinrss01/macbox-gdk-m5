//! Keeps the threads that record command lists on the processor's fastest cores.
//!
//! macOS sorts runnable threads into a few classes by priority, and places one
//! on a slower core when threads of its own class or a higher one already keep
//! the fast ones busy. The priorities a console title gives its threads mostly
//! fall into the same class, so its other workers push the recorders away. The
//! highest priority below real time is the one in a class of its own.

use std::cell::Cell;
use std::sync::OnceLock;

/// Lists a thread records before it counts as a recorder.
const LISTS: u32 = 64;

/// `MACBOX_METAL_RECORD_FIRST=1`: the threads that record lists, and the one
/// that hands them to the GPU, get the highest priority below real time.
fn wanted() -> bool {
    static WANTED: OnceLock<bool> = OnceLock::new();
    *WANTED.get_or_init(|| wants(std::env::var("MACBOX_METAL_RECORD_FIRST").ok().as_deref()))
}

fn wants(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// Counts a list and says whether the thread has just become a recorder.
fn counted(left: &Cell<u32>) -> bool {
    match left.get() {
        0 => false,
        n => {
            left.set(n - 1);
            n == 1
        }
    }
}

/// The calling thread starts to record a list.
pub(crate) fn recording() {
    thread_local! {
        static LEFT: Cell<u32> = const { Cell::new(LISTS) };
    }
    if LEFT.with(counted) {
        raise("records lists");
    }
}

/// Raises the calling thread if asked for.
pub(crate) fn raise(role: &str) {
    if wanted() && raise_current() {
        tracing::info!(role, "MACBOX_METAL_RECORD_FIRST: thread raised above the title's other workers");
    }
}

fn raise_current() -> bool {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
    // SAFETY: a plain call on our own thread.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_turns_it_on() {
        assert!(wants(Some("1")) && wants(Some(" 1 ")));
        assert!(!wants(None) && !wants(Some("")) && !wants(Some("0")) && !wants(Some("true")));
    }

    #[test]
    fn a_thread_is_a_recorder_once_after_enough_lists() {
        let left = Cell::new(3);
        let told: Vec<bool> = (0..6).map(|_| counted(&left)).collect();
        assert_eq!(told, [false, false, true, false, false, false]);
    }

    #[test]
    fn raising_changes_the_calling_thread_alone() {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
        // SAFETY: plain queries of our own threads.
        let mine = || unsafe { GetThreadPriority(GetCurrentThread()) };
        let before = mine();
        let raised = std::thread::spawn(move || {
            assert!(raise_current());
            mine()
        });
        assert_eq!(raised.join().unwrap(), THREAD_PRIORITY_TIME_CRITICAL);
        assert_eq!(mine(), before);
    }
}
