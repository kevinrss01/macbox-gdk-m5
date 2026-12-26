//! Some converters can emit an unsigned 64-bit texture min/max only when
//! the caller discards the previous value. GLC asks for that value back.
//! Keep the hardware path for reductions, which can run once per fragment.

use gdk_shader::gfx10::{Fields, Instruction};

pub(super) fn fetches_wide_minmax(inst: &Instruction) -> bool {
    matches!(inst.name(), Some("image_atomic_umin" | "image_atomic_umax"))
        && matches!(
            inst.fields(false),
            Fields::Image { dmask, cache, d16: false, .. }
                if cache.glc && dmask.count_ones() == 2
        )
}

/// Reuse the translator's cache-keyed implementation for this program.
/// A separate load followed by a native max would race other writers.
#[cfg(windows)]
pub(super) fn lock_options(options: &mut gdk_shader::emit::Options) {
    options.atomic_locks = true;
    options.atomic_lock_rounds = std::env::var("MACBOX_ATOMIC_LOCK_ROUNDS").as_deref() != Ok("0");
    options.atomic_lock_helpers = crate::mac_switches::lock_writers(true)[0];
    // This program consumes the previous value. Every writer participates.
    options.atomic_lock_keys = false;
    options.atomic_umax = false;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(op: u32, mask: u32, glc: bool) -> Instruction {
        let word = 0xf000_1008 | (op << 18) | (u32::from(glc) << 13) | (mask << 8);
        let bytes: Vec<u8> = [word, 0x103, 0xbf81_0000]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        gdk_shader::gfx10::decode(&bytes).unwrap().remove(0)
    }

    #[test]
    fn returning_wide_minmax_needs_its_old_value() {
        for op in [0x15, 0x17] {
            assert!(fetches_wide_minmax(&image(op, 3, true)));
            assert!(fetches_wide_minmax(&image(op, 0xc, true)));
            assert!(!fetches_wide_minmax(&image(op, 1, true)));
            assert!(!fetches_wide_minmax(&image(op, 3, false)));
        }
    }

    #[test]
    fn other_image_operations_are_unchanged() {
        for op in [0, 0x10, 0x11, 0x14, 0x16] {
            assert!(!fetches_wide_minmax(&image(op, 3, true)));
        }
    }
}
