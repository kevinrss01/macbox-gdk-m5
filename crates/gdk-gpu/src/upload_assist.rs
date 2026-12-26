//! Optional CPU helpers for a full batch of viewed textures. The caller
//! participates, and the scope ends before any upload can be published.
//! Short-lived references (including the dirty work) never leave the batch.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

fn helpers_for(shared: usize, setting: Option<&str>) -> usize {
    let limit = setting
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|n| (1..=5).contains(n))
        .unwrap_or(5);
    shared.saturating_sub(1).min(limit)
}

#[cfg(windows)]
fn build_pool(helpers: usize, boost: bool) -> Result<rayon::ThreadPool, rayon::ThreadPoolBuildError> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(helpers)
        .thread_name(|i| format!("upload-{i}"))
        .start_handler(move |i| {
            use windows_sys::Win32::System::Threading::{
                GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
            };
            if boost {
                // SAFETY: the pseudo-handle refers to this dedicated worker alone.
                let raised = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
                if raised == 0 {
                    tracing::warn!(worker = i, "upload helper priority unchanged");
                }
            }
        })
        .build()
}

#[cfg(windows)]
pub(crate) fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        if std::env::var_os("MACBOX_UPLOAD_ASSIST").as_deref() != Some(std::ffi::OsStr::new("1")) {
            return None;
        }
        let helpers = helpers_for(rayon::current_num_threads(), std::env::var("MACBOX_UPLOAD_HELPERS").ok().as_deref());
        if helpers == 0 {
            return None;
        }
        let boost = std::env::var("MACBOX_UPLOAD_ABOVE_NORMAL").as_deref() == Ok("1");
        match build_pool(helpers, boost) {
            Ok(pool) => {
                tracing::info!(helpers, boost, "assisting full texture uploads");
                Some(pool)
            }
            Err(error) => {
                tracing::warn!(%error, "using shared workers for texture uploads");
                None
            }
        }
    })
    .as_ref()
}

pub(crate) fn run<T: Send + Sync>(
    pool: &rayon::ThreadPool,
    count: usize,
    work: impl Fn(usize) -> T + Sync,
) -> Vec<T> {
    if count < 2 {
        return (0..count).map(work).collect();
    }
    // Reserve the first (usually heaviest) bucket for the submitting thread.
    // Atomic tickets have a single owner. Slots keep the original command
    // order even when helpers finish earlier or a bucket takes longer.
    let slots: Vec<_> = (0..count).map(|_| OnceLock::new()).collect();
    let next = AtomicUsize::new(1);
    let consume = || loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        if i >= count {
            break;
        }
        slots[i].get_or_init(|| work(i));
    };
    pool.in_place_scope(|scope| {
        for _ in 0..pool.current_num_threads().min(count - 1) {
            scope.spawn(|_| consume());
        }
        slots[0].get_or_init(|| work(0));
        consume();
    });
    slots
        .into_iter()
        .map(|slot| slot.into_inner().expect("unfilled upload bucket"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn limits_can_only_shrink_the_dedicated_team() {
        for invalid in [None, Some("0"), Some("6"), Some("-1"), Some("yes")] {
            assert_eq!(helpers_for(12, invalid), 5);
        }
        for n in 1..=5 {
            let s = n.to_string();
            for shared in 0_usize..10 {
                assert_eq!(helpers_for(shared, Some(&s)), shared.saturating_sub(1).min(n));
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn requested_priority_is_local_to_upload_workers() {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, GetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_NORMAL,
        };
        // SAFETY: a query about this thread.
        let priority = || unsafe { GetThreadPriority(GetCurrentThread()) };
        let caller = priority();
        for boost in [false, true] {
            let team = build_pool(3, boost).unwrap();
            let wanted = if boost { THREAD_PRIORITY_ABOVE_NORMAL } else { THREAD_PRIORITY_NORMAL };
            assert_eq!(team.broadcast(|_| priority()), vec![wanted; 3]);
            assert_eq!(run(&team, 9, |i| i * 2), (0..9).map(|i| i * 2).collect::<Vec<_>>());
            assert_eq!(priority(), caller);
        }
    }

    #[test]
    fn caller_and_helpers_finish_each_borrowed_bucket_once_in_order() {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(2)
            .build()
            .unwrap();
        let caller = thread::current().id();
        for n in [0, 1, 2, 6, 12, 179] {
            let input: Vec<_> = (0..n).map(|i| i * 7).collect();
            let visits: Vec<_> = (0..n).map(|_| AtomicUsize::new(0)).collect();
            let result = run(&pool, n, |i| {
                if i == 0 {
                    assert_eq!(thread::current().id(), caller);
                    thread::yield_now();
                }
                assert_eq!(visits[i].fetch_add(1, Ordering::Relaxed), 0);
                input[i]
            });
            assert_eq!(result, input);
        }
    }

    #[test]
    fn caller_and_helpers_match_row_bands_including_padded_rows() {
        use gdk_formats::texture::{Desc, Dimension, Layout, Swizzle};
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(3)
            .build()
            .unwrap();
        let cases = [
            (1024, 1024, 4, 16, Swizzle::SW_64KB_D),
            (1537, 973, 4, 8, Swizzle::SW_64KB_S),
            (895, 617, 1, 4, Swizzle::SW_4KB_S),
            (1263, 479, 1, 4, Swizzle::SW_64KB_D),
        ];
        let layouts: Vec<_> = cases
            .iter()
            .map(|&(width, height, block, element_bytes, swizzle)| {
                let layout = Layout::new(&Desc {
                    dimension: Dimension::Tex2d,
                    width,
                    height,
                    block,
                    element_bytes,
                    swizzle,
                    depth: 1,
                    mips: 1,
                    samples: 1,
                })
                .unwrap();
                let pitch = (layout.mips[0].width * element_bytes).next_multiple_of(256) as usize;
                let source: Vec<_> = (0..layout.size)
                    .map(|i| (i ^ (i >> 7) ^ (i >> 16)) as u8)
                    .collect();
                (layout, source, pitch)
            })
            .collect();
        let flat = run(&pool, layouts.len(), |i| {
            let (layout, source, pitch) = &layouts[i];
            let size = *pitch * layout.mips[0].height as usize;
            let mut out = vec![0x75; size];
            layout.detile(source, 0, 0, &mut out, *pitch, size).unwrap();
            out
        });
        for ((layout, source, pitch), actual) in layouts.iter().zip(flat) {
            let height = layout.mips[0].height;
            let rows = height.div_ceil(4).next_multiple_of(16);
            let mut bands = vec![0x75; actual.len()];
            for (i, dst) in bands.chunks_mut(rows as usize * *pitch).enumerate() {
                let start = i as u32 * rows;
                layout
                    .detile_rows_band(source, 0, 0, dst, *pitch, start..height.min(start + rows))
                    .unwrap();
            }
            assert!(actual == bands);
        }
    }

    #[test]
    fn incomplete_batch_drops_all_results_before_unwinding() {
        struct Item<'a>(&'a AtomicUsize);
        impl Drop for Item<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::Relaxed);
            }
        }
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(2)
            .build()
            .unwrap();
        for fail in [0, 2, 6] {
            let live = AtomicUsize::new(0);
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run(&pool, 7, |i| {
                    assert_ne!(i, fail);
                    live.fetch_add(1, Ordering::Relaxed);
                    Item(&live)
                })
            }));
            assert!(outcome.is_err());
            assert_eq!(live.load(Ordering::Relaxed), 0);
        }
        assert_eq!(run(&pool, 3, |i| i), [0, 1, 2]);
    }
}
