//! Pure selection for the background memory sweep. The device code owns
//! the snapshot and rechecks every candidate under its write locks.

pub(crate) type SnapshotEntry = (usize, usize, bool, u64, u64);

/// The input comes from a BTreeMap keyed by (start, length). Take no
/// descriptor locks for fresh spans or those beyond the eviction quota.
/// A pin seen in the containment pass remains a pin in the budget pass.
pub(crate) fn candidates(
    snapshot: &[SnapshotEntry],
    frame: u64,
    pressure: bool,
    mut has_live_uses: impl FnMut(u64) -> bool,
) -> Vec<(usize, usize)> {
    const OWNED_BYTES_LIMIT: u64 = 16 << 20;
    const OWNED_COUNT_LIMIT: usize = 24;
    const MAX_EVICT: usize = 32;
    debug_assert!(
        snapshot
            .windows(2)
            .all(|p| (p[0].0, p[0].1) < (p[1].0, p[1].1))
    );
    let entries: Vec<_> = snapshot
        .iter()
        .map(|&(s, l, owned, lu, _)| (s, l, owned, lu))
        .collect();
    let min_age = if pressure {
        15
    } else if entries.iter().filter(|e| e.2).count() > 128 {
        30
    } else {
        60
    };
    let mut cached = vec![None; snapshot.len()];
    let mut is_pinned = |s, l| {
        let Ok(i) = snapshot.binary_search_by_key(&(s, l), |e| (e.0, e.1)) else {
            // Conservatively retain an unknown span.
            return true;
        };
        *cached[i].get_or_insert_with(|| has_live_uses(snapshot[i].4))
    };
    select_evictable_spans(
        &entries,
        frame,
        min_age,
        OWNED_BYTES_LIMIT,
        OWNED_COUNT_LIMIT,
        MAX_EVICT,
        &mut is_pinned,
    )
}

/// Selects spans eligible for background eviction:
/// 1. Any span strictly contained inside another span in `entries` once unused
///    for at least 4 frames (owned) or 30 frames (virtual).
/// 2. Cold owned spans unused for at least `min_age` frames when total
///    remaining owned spans exceed `owned_bytes_limit` or `owned_count_limit`.
///
/// `is_pinned` names spans a live descriptor still uses. They are never
/// picked, so they cannot spend `max_evict` on calls that cannot evict them.
/// They still count as live owned bytes and entries.
fn select_evictable_spans(
    entries: &[(usize, usize, bool, u64)],
    frame: u64,
    min_age: u64,
    owned_bytes_limit: u64,
    owned_count_limit: usize,
    max_evict: usize,
    is_pinned: &mut dyn FnMut(usize, usize) -> bool,
) -> Vec<(usize, usize)> {
    if entries.is_empty() || max_evict == 0 {
        return Vec::new();
    }
    let mut sorted: Vec<(usize, usize, bool, u64)> = entries.to_vec();
    sorted.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut live_owned: Vec<(u64, usize, usize)> = Vec::new();
    let mut owned_bytes = 0u64;
    let mut max_end = 0usize;
    for &(s, l, owned, last_used) in &sorted {
        let end = s.saturating_add(l);
        let age = frame.saturating_sub(last_used);
        if end <= max_end
            && age >= if owned { 4 } else { 30 }
            && out.len() < max_evict
            && !is_pinned(s, l)
        {
            out.push((s, l));
            continue;
        }
        if end > max_end {
            max_end = end;
        }
        if owned {
            owned_bytes = owned_bytes.saturating_add(l as u64);
            live_owned.push((last_used, s, l));
        }
    }
    if out.len() < max_evict
        && (owned_bytes > owned_bytes_limit || live_owned.len() > owned_count_limit)
    {
        live_owned.sort_unstable_by_key(|&(lu, _, _)| lu);
        let mut rem_count = live_owned.len();
        for (lu, s, l) in live_owned {
            if out.len() >= max_evict
                || (owned_bytes <= owned_bytes_limit && rem_count <= owned_count_limit)
            {
                break;
            }
            if frame.saturating_sub(lu) >= min_age && !is_pinned(s, l) {
                out.push((s, l));
                owned_bytes = owned_bytes.saturating_sub(l as u64);
                rem_count -= 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn large_fresh_and_uncovered_virtual_sets_need_no_pin_queries() {
        let spans: Vec<_> = (0..400)
            .map(|i| {
                (
                    i * 4096,
                    4096,
                    i % 2 == 0,
                    if i % 2 == 0 { 100 } else { 1 },
                    i as u64,
                )
            })
            .collect();
        assert!(candidates(&spans, 100, true, |_| panic!("queried an ineligible span")).is_empty());
    }

    #[test]
    fn pinned_subspans_are_checked_once_and_still_count_toward_the_budget() {
        let mut spans = vec![(0, 40 * 4096, true, 200, 1)];
        for i in 1..=30 {
            spans.push((i * 4096, 4096, true, i as u64, i as u64 + 1));
        }
        spans.push((50 * 4096, 4096, true, 1, 80));
        let mut seen = BTreeSet::new();
        let picked = candidates(&spans, 200, false, |id| {
            assert!(seen.insert(id));
            id != 80
        });
        assert_eq!(picked, [(50 * 4096, 4096)]);
        assert_eq!(seen.len(), 31);
    }

    #[test]
    fn across_the_quota_the_sweep_does_not_inspect_any_more_slots() {
        let spans: Vec<_> = (0..2048)
            .map(|i| (i * 4096, 4096, true, i as u64, i as u64))
            .collect();
        let mut calls = 0;
        let picked = candidates(&spans, 3000, false, |id| {
            calls += 1;
            id % 2 == 0
        });
        assert_eq!((calls, picked.len()), (64, 32));
    }

    #[test]
    fn low_memory_threshold_and_same_start_different_lengths() {
        let spans = [
            (0, 8, false, 71, 1),
            (0, 16, false, 70, 2),
            (0, 32, false, 100, 3),
            (64, 20 << 20, true, 85, 4),
        ];
        assert_eq!(candidates(&spans, 100, false, |_| false), [(0, 16)]);
        assert_eq!(
            candidates(&spans, 100, true, |_| false),
            [(0, 16), (64, 20 << 20)]
        );
        assert_eq!(
            candidates(&spans, 100, true, |id| id == 2),
            [(64, 20 << 20)]
        );
    }
    #[test]
    fn select_evictable_spans_picks_subsumed_and_oldest_cold_owned_spans() {
        let entries = [
            // Subsumed owned span (covered by 0x1000..+0x4000), age 10 >= 4 -> evict.
            (0x1000, 0x2000, true, 190),
            // Enclosing owned span (fresh), age 1 -> keep.
            (0x1000, 0x4000, true, 199),
            // Subsumed virtual span, age 10 < 30 -> keep; age 40 >= 30 -> evict.
            (0x2000, 0x1000, false, 190),
            (0x3000, 0x1000, false, 160),
            // Cold standalone owned spans exceeding byte limit (0x1000 each, limit 0x5000).
            (0x10_0000, 0x2000, true, 10),
            (0x20_0000, 0x2000, true, 15),
            (0x30_0000, 0x2000, true, 195), // fresh (< min_age 180) -> keep
        ];
        let picked = select_evictable_spans(&entries, 200, 180, 0x5000, 10, 64, &mut |_, _| false);
        assert_eq!(
            picked,
            vec![
                (0x1000, 0x2000),
                (0x3000, 0x1000),
                (0x10_0000, 0x2000),
                (0x20_0000, 0x2000)
            ]
        );
    }

    #[test]
    fn select_evictable_spans_pinned_spans_do_not_use_the_eviction_quota() {
        // Enclosing fresh owned span, so the 300 spans below are subsumed by it.
        let mut entries = vec![(0x1000, 0x100_0000, true, 199)];
        // 300 old subsumed owned spans, all named by a live descriptor.
        let pinned_range = 0x1100..=0x1000 + 300 * 0x100;
        for i in 1..=300 {
            entries.push((0x1000 + i * 0x100, 0x100, true, 10));
        }
        // One old standalone owned span; owned bytes exceed the limit only because of it.
        entries.push((0x2000_0000, 0x2000, true, 10));
        // Quota 64: before the fix the 300 pinned spans filled it and the cold span was never picked.
        let picked = select_evictable_spans(&entries, 200, 180, 0x1000, 0, 64, &mut |s, _| {
            pinned_range.contains(&s)
        });
        assert_eq!(picked, vec![(0x2000_0000, 0x2000)]);
    }
}
