//! Optional in-memory reuse of complete zlib decodes. File reads, validation,
//! page publication, and queue ordering stay on their usual paths.
//!
//! Sampling only chooses a slot and controls admission. A hit always requires
//! the same destination size and an exact match of all compressed bytes.

use std::collections::hash_map::DefaultHasher;
use std::hash::Hasher;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

const PAGE: usize = 64 << 10;
const SLOTS: usize = 1024;
const HISTORY: usize = 16384;

struct Entry {
    tag: u64,
    source: Box<[u8]>,
    decoded: Box<[u8]>,
}

pub(super) struct Cache {
    slots: Box<[Mutex<Option<Arc<Entry>>>]>,
    recent: Box<[AtomicU64]>,
    hits: AtomicU64,
    misses: AtomicU64,
    saved: AtomicU64,
}

fn sample(source: &[u8], size: usize) -> u64 {
    let mut tag = DefaultHasher::new();
    tag.write_usize(size);
    tag.write_usize(source.len());
    if source.len() <= 48 {
        tag.write(source);
    } else {
        tag.write(&source[..16]);
        tag.write(&source[source.len() / 2 - 8..source.len() / 2 + 8]);
        tag.write(&source[source.len() - 16..]);
    }
    tag.finish()
}

impl Cache {
    pub fn new() -> Self {
        Self {
            slots: (0..SLOTS).map(|_| Mutex::new(None)).collect(),
            recent: (0..HISTORY).map(|_| AtomicU64::new(0)).collect(),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            saved: AtomicU64::new(0),
        }
    }

    pub fn take_stats(&self) -> (u64, u64, u64) {
        (
            self.hits.swap(0, Relaxed),
            self.misses.swap(0, Relaxed),
            self.saved.swap(0, Relaxed),
        )
    }

    pub fn decode<E>(
        &self,
        source: &[u8],
        out: &mut [u8],
        inflate: impl FnOnce(&[u8], &mut [u8]) -> Result<usize, E>,
    ) -> Result<usize, E> {
        // At most 128 MiB of resident payload, plus transient worker copies.
        if !(8192..=PAGE).contains(&out.len()) || source.is_empty() || source.len() >= out.len() {
            return inflate(source, out);
        }
        let tag = sample(source, out.len());
        let slot = &self.slots[tag as usize % SLOTS];
        // Never hold a slot lock while copying to a destination or inflating.
        let candidate = {
            let guard = slot.lock().unwrap_or_else(|e| e.into_inner());
            guard.as_ref().filter(|e| e.tag == tag).cloned()
        };
        if let Some(entry) = candidate
            && entry.decoded.len() == out.len()
            && entry.source.as_ref() == source
        {
            out.copy_from_slice(&entry.decoded);
            self.hits.fetch_add(1, Relaxed);
            self.saved.fetch_add(out.len() as u64, Relaxed);
            return Ok(out.len());
        }
        self.misses.fetch_add(1, Relaxed);
        let n = inflate(source, out)?;
        // A second observation admits a stream. Sequential reads should not
        // displace the working set, and short decodes leave the tail alone.
        if n == out.len() && self.recent[tag as usize % HISTORY].swap(tag, Relaxed) == tag {
            let new = Arc::new(Entry {
                tag,
                source: source.into(),
                decoded: out.into(),
            });
            let old = slot.lock().unwrap_or_else(|e| e.into_inner()).replace(new);
            drop(old);
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fill(src: &[u8], out: &mut [u8]) -> Result<usize, ()> {
        out.fill(src[24]);
        Ok(out.len())
    }

    #[test]
    fn matching_samples_cannot_substitute_different_payloads() {
        let c = Cache::new();
        let a = [0u8; 128];
        let mut b = a;
        b[24] = 77;
        let mut out = vec![0u8; PAGE];
        assert_eq!(sample(&a, PAGE), sample(&b, PAGE));
        for src in [&a, &a, &a, &b, &a, &a] {
            assert_eq!(c.decode(src, &mut out, fill), Ok(PAGE));
            assert!(out.iter().all(|&x| x == src[24]));
        }
        assert_eq!(c.take_stats(), (2, 4, 2 * PAGE as u64));
        assert_eq!(c.take_stats(), (0, 0, 0));
    }

    #[test]
    fn errors_and_short_streams_are_never_admitted() {
        let c = Cache::new();
        let mut out = vec![19; 8192];
        for _ in 0..4 {
            assert_eq!(c.decode(&[1], &mut out, |_, _| Err(7)), Err(7));
            assert_eq!(
                c.decode(&[1], &mut out, |_, out| {
                    out[..6].fill(5);
                    Ok::<_, u8>(6)
                }),
                Ok(6)
            );
            assert!(out[6..].iter().all(|&x| x == 19));
        }
        assert_eq!(c.take_stats(), (0, 8, 0));
    }

    #[test]
    fn sizes_and_partial_buffers_are_isolated() {
        let c = Cache::new();
        let src = [13; 128];
        let mut out = vec![0; PAGE + 1];
        for n in [8192, 8192, 8192, 8191, 16384, PAGE, PAGE + 1] {
            assert_eq!(c.decode(&src, &mut out[..n], fill), Ok(n));
        }
        assert_eq!(c.take_stats(), (1, 4, 8192));
    }

    #[test]
    fn concurrent_replacements_keep_the_data_of_each_read() {
        let c = Cache::new();
        std::thread::scope(|s| {
            for id in 0..4 {
                let c = &c;
                s.spawn(move || {
                    let mut out = vec![0; 8192];
                    let mut src = [0; 128];
                    src[24] = id;
                    for _ in 0..128 {
                        out.fill(255);
                        c.decode(&src, &mut out, fill).unwrap();
                        assert!(out.iter().all(|&v| v == id));
                    }
                });
            }
        });
    }
}
