//! Allocate cleared descriptor tables without touching every slot.
use std::alloc::{Layout, alloc_zeroed, handle_alloc_error};
use std::sync::atomic::AtomicU64;

/// # Safety
/// The type must be valid when all its bytes are zero.
pub(super) unsafe trait Zeroed {}

// SAFETY: zero is a valid atomic word.
unsafe impl Zeroed for AtomicU64 {}

/// Keep the OS's lazy zero pages even on compilers predating
/// `Box::new_zeroed_slice`. Slot marks need a full cache line of alignment.
pub(super) fn zeroed_slots<T: Zeroed>(len: usize) -> Box<[T]> {
    const { assert!(size_of::<T>() > 0) };
    if len == 0 {
        return Box::default();
    }
    let layout = Layout::array::<T>(len).expect("descriptor table too large");
    // SAFETY: the array has nonzero size and the alignment of T.
    let slots = unsafe { alloc_zeroed(layout) }.cast::<T>();
    if slots.is_null() {
        handle_alloc_error(layout);
    }
    // SAFETY: Zeroed makes every element valid. The slice has the exact
    // layout of the global allocation, whose sole owner becomes the Box.
    unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(slots, len)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;

    #[repr(C, align(64))]
    struct Marks([AtomicU64; 7]);

    // SAFETY: only atomic words and trailing padding.
    unsafe impl Zeroed for Marks {}

    #[test]
    fn atomic_slots_preserve_alignment_zeroes_and_independent_writes() {
        for n in [0, 1, 63, 64, 65, 4097] {
            let slots = zeroed_slots::<Marks>(n);
            assert_eq!(slots.len(), n);
            assert!(slots.as_ptr().is_aligned());
            for (i, slot) in slots.iter().enumerate() {
                assert!(slot.0.iter().all(|word| word.load(Relaxed) == 0));
                slot.0[6].store(i as u64 + 1, Relaxed);
            }
            for (i, slot) in slots.iter().enumerate() {
                assert_eq!(slot.0[0].load(Relaxed), 0);
                assert_eq!(slot.0[6].load(Relaxed), i as u64 + 1);
            }
        }
    }

    #[test]
    #[should_panic(expected = "descriptor table too large")]
    fn an_unrepresentable_size_is_rejected_before_allocation() {
        let _ = zeroed_slots::<AtomicU64>(usize::MAX);
    }
}
