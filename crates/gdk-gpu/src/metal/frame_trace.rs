//! Opt-in per-present samples for CPU work in the Metal path.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

#[derive(Default)]
struct Work {
    calls: AtomicU64,
    nanoseconds: AtomicU64,
}

impl Work {
    fn note(&self, elapsed: Duration) {
        self.calls.fetch_add(1, Relaxed);
        self.nanoseconds
            .fetch_add(elapsed.as_nanos() as u64, Relaxed);
    }

    fn take(&self) -> (u64, u64) {
        (
            self.calls.swap(0, Relaxed),
            self.nanoseconds.swap(0, Relaxed) / 1000,
        )
    }
}

#[derive(Default)]
pub(crate) struct Counters {
    lists: Work,
    pipeline_requests: AtomicU64,
    pending_pipelines: Work,
    submits: Work,
    full_uploads: Work,
    upload_prep: Work,
    assisted_buckets: AtomicU64,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Sample {
    pub(crate) list_calls: u64,
    pub(crate) list_us: u64,
    pub(crate) pipeline_requests: u64,
    pub(crate) pipeline_pending: u64,
    pub(crate) pipeline_ready_us: u64,
    pub(crate) submit_calls: u64,
    pub(crate) submit_us: u64,
    pub(crate) upload_full_us: u64,
    pub(crate) upload_prep_us: u64,
    pub(crate) assisted_buckets: u64,
}

impl Counters {
    /// `calls` recording calls that took `elapsed` together.
    pub(crate) fn lists(&self, calls: u64, elapsed: Duration) {
        self.lists.calls.fetch_add(calls, Relaxed);
        self.lists.nanoseconds.fetch_add(elapsed.as_nanos() as u64, Relaxed);
    }

    pub(crate) fn pipeline_request(&self) {
        self.pipeline_requests.fetch_add(1, Relaxed);
    }

    pub(crate) fn pending_pipeline(&self, elapsed: Duration) {
        self.pending_pipelines.note(elapsed);
    }

    pub(crate) fn submit(&self, elapsed: Duration) {
        self.submits.note(elapsed);
    }

    pub(crate) fn full_upload(&self, elapsed: Duration) {
        self.full_uploads.note(elapsed);
    }

    pub(crate) fn upload_prep(&self, elapsed: Duration, assisted_buckets: usize) {
        self.upload_prep.note(elapsed);
        self.assisted_buckets.fetch_add(assisted_buckets as u64, Relaxed);
    }

    pub(crate) fn take(&self) -> Sample {
        let (list_calls, list_us) = self.lists.take();
        let (pipeline_pending, pipeline_ready_us) = self.pending_pipelines.take();
        let (submit_calls, submit_us) = self.submits.take();
        Sample {
            list_calls,
            list_us,
            pipeline_requests: self.pipeline_requests.swap(0, Relaxed),
            pipeline_pending,
            pipeline_ready_us,
            submit_calls,
            submit_us,
            upload_full_us: self.full_uploads.take().1,
            upload_prep_us: self.upload_prep.take().1,
            assisted_buckets: self.assisted_buckets.swap(0, Relaxed),
        }
    }
}

thread_local! {
    /// This thread's recording calls since a list closed on it, and the time in
    /// them (`feed::cycles`): thousands a frame, on several threads.
    static LISTS: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
}

/// A recording call took `cycles`.
#[inline]
pub(crate) fn note_list(cycles: u64) {
    LISTS.with(|l| {
        let (calls, spent) = l.get();
        l.set((calls + 1, spent + cycles));
    });
}

/// Adds this thread's recording calls to the frame's (at a list's close).
pub(crate) fn flush_lists() {
    let Some(counters) = counters() else { return };
    let (calls, spent) = LISTS.with(|l| l.replace((0, 0)));
    if calls != 0 {
        counters.lists(calls, Duration::from_nanos(super::feed::nanoseconds(spent)));
    }
}

/// Timing is independent of the existing periodic Metal statistics.
pub(crate) fn counters() -> Option<&'static Counters> {
    static COUNTERS: OnceLock<Option<Counters>> = OnceLock::new();
    COUNTERS
        .get_or_init(|| {
            std::env::var_os("MACBOX_METAL_FRAME_TRACE")
                .is_some_and(|value| value == "1")
                .then(Counters::default)
        })
        .as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_recording_and_submit_are_taken_once_per_present() {
        // Two recordings, including one pending pipeline, and a submit.
        let counters = Counters::default();
        counters.lists(2, Duration::from_micros(550));
        counters.pipeline_request();
        counters.pipeline_request();
        counters.pending_pipeline(Duration::from_micros(400));
        counters.submit(Duration::from_micros(75));
        counters.upload_prep(Duration::from_micros(87), 6);
        counters.full_upload(Duration::from_micros(163));
        assert_eq!(
            counters.take(),
            Sample {
                list_calls: 2,
                list_us: 550,
                pipeline_requests: 2,
                pipeline_pending: 1,
                pipeline_ready_us: 400,
                submit_calls: 1,
                submit_us: 75,
                upload_full_us: 163,
                upload_prep_us: 87,
                assisted_buckets: 6,
            }
        );
        assert_eq!(counters.take(), Sample::default());

        counters.submit(Duration::from_micros(10));
        assert_eq!(
            counters.take(),
            Sample {
                submit_calls: 1,
                submit_us: 10,
                ..Sample::default()
            }
        );
    }
}
