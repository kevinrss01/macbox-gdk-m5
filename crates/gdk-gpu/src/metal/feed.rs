//! Opt-in timeline of how command lists reach the GPU (`MACBOX_METAL_FEED_TRACE=1`).
//!
//! Records when lists are recorded, submitted, encoded and completed, so a gap
//! on the GPU can be attributed to the step that caused it. Two consecutive
//! frames out of every [`PERIOD`] are kept. Nothing is recorded when it is off.

use std::cell::Cell;
use std::fmt::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

const PERIOD: u64 = 12;
const KEPT: u64 = 2;
/// Events kept for one frame. More are counted but dropped.
const CAP: usize = 4096;

/// One event: its letter, thread, start and end, then up to three details.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Event {
    pub(crate) kind: char,
    pub(crate) thread: u32,
    pub(crate) from: u64,
    pub(crate) to: u64,
    pub(crate) more: [u64; 3],
}

/// Time a list spent in its recording calls.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ListWork {
    pub(crate) from: u64,
    /// In [`cycles`].
    pub(crate) inside: u64,
    pub(crate) calls: u32,
}

/// What a recording call was, then the steps timed inside such calls.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Phase {
    Draw,
    Indexed,
    Mesh,
    Dispatch,
    Indirect,
    ComputeArguments,
    DrawArguments,
    Mirror,
    Access,
    Barrier,
    Pass,
}
const NAMES: [&str; 11] = [
    "draw", "indexed", "mesh", "dispatch", "indirect", "compute_arguments", "draw_arguments", "mirror", "access", "barrier", "pass",
];
static SPENT: [(AtomicU64, AtomicU64); NAMES.len()] = [const { (AtomicU64::new(0), AtomicU64::new(0)) }; NAMES.len()];
/// Frames summed in one report of the phases.
const REPORT: u64 = 150;

thread_local! {
    static LOCAL: [Cell<(u64, u64)>; NAMES.len()] = const { [const { Cell::new((0, 0)) }; NAMES.len()] };
}

/// Adds the time until it drops to a phase.
pub(crate) struct Span(Phase, u64);

/// The processor's counter: a fraction of what the performance counter costs,
/// for what is timed thousands of times a frame ([`nanoseconds`]).
#[inline]
pub(crate) fn cycles() -> u64 {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: every x86-64 processor has it.
    unsafe {
        std::arch::x86_64::_rdtsc()
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        START.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64 + 1
    }
}

/// How long `count` of [`cycles`] took.
pub(crate) fn nanoseconds(count: u64) -> u64 {
    static RATE: OnceLock<f64> = OnceLock::new();
    let rate = RATE.get_or_init(|| {
        let (from, first) = (std::time::Instant::now(), cycles());
        while from.elapsed() < std::time::Duration::from_millis(2) {
            std::hint::spin_loop();
        }
        from.elapsed().as_nanos() as f64 / cycles().saturating_sub(first).max(1) as f64
    });
    (count as f64 * rate) as u64
}

#[inline]
pub(crate) fn span(phase: Phase) -> Option<Span> {
    on().then(|| Span(phase, cycles()))
}

impl Drop for Span {
    fn drop(&mut self) {
        let took = cycles().saturating_sub(self.1);
        LOCAL.with(|l| {
            let cell = &l[self.0 as usize];
            let (calls, ticks) = cell.get();
            cell.set((calls + 1, ticks + took));
        });
    }
}

/// Adds this thread's phases to the totals (at a list's close).
pub(crate) fn flush() {
    flush_parts();
    LOCAL.with(|l| {
        for (cell, total) in l.iter().zip(&SPENT) {
            let (calls, ticks) = cell.replace((0, 0));
            if calls != 0 {
                total.0.fetch_add(calls, Relaxed);
                total.1.fetch_add(ticks, Relaxed);
            }
        }
    });
}

/// What a stretch of a recording call did, finer than a [`Phase`].
#[derive(Clone, Copy, Debug)]
pub(crate) enum Part {
    MirrorStart,
    Stripe,
    Clear,
    ConstantHit,
    Constant,
    PlacedHit,
    Placed,
    View,
    PlacedView,
    Miss,
    Made,
    MirrorEnd,
    Roots,
    Tables,
    Uses,
    Before,
    State,
    Emit,
    WrapWalk,
    RootWalk,
    HoldWalk,
    RootConstants,
    RootViews,
    Noted,
    PlacedName,
    PlacedPlace,
    PlacedKeep,
    PlacedFind,
    PlacedStore,
}
const PARTS: [&str; 29] = [
    "mirror_start", "stripe", "clear", "constant_hit", "constant", "placed_hit", "placed", "view", "placed_view", "miss",
    "made", "mirror_end", "roots", "tables", "uses", "before", "state", "emit", "wrap_walk", "root_walk", "hold_walk", "root_constants", "root_views", "noted",
    "placed_name", "placed_place", "placed_keep", "placed_find", "placed_store",
];
static PART_SPENT: [(AtomicU64, AtomicU64); PARTS.len()] = [const { (AtomicU64::new(0), AtomicU64::new(0)) }; PARTS.len()];
thread_local! {
    static PART_LOCAL: [Cell<(u64, u64)>; PARTS.len()] = const { [const { Cell::new((0, 0)) }; PARTS.len()] };
}

/// Splits a stretch of work: each mark counts the time since the last one.
pub(crate) struct Lap(u64);

impl Lap {
    #[inline]
    pub(crate) fn start() -> Self {
        Lap(if on() { cycles() } else { 0 })
    }

    /// Leaves out the time since the last mark.
    #[inline]
    pub(crate) fn skip(&mut self) {
        if self.0 != 0 {
            self.0 = cycles();
        }
    }

    #[inline]
    pub(crate) fn mark(&mut self, part: Part) {
        if self.0 != 0 {
            let t = cycles();
            PART_LOCAL.with(|l| {
                let cell = &l[part as usize];
                let (calls, spent) = cell.get();
                cell.set((calls + 1, spent + t.saturating_sub(self.0)));
            });
            self.0 = t;
        }
    }
}

fn flush_parts() {
    PART_LOCAL.with(|l| {
        for (cell, total) in l.iter().zip(&PART_SPENT) {
            let (calls, spent) = cell.replace((0, 0));
            if calls != 0 {
                total.0.fetch_add(calls, Relaxed);
                total.1.fetch_add(spent, Relaxed);
            }
        }
    });
}

/// Every part's calls and nanoseconds a call, over the frames since the last report.
fn report_parts(frame: u64) {
    tracing::info!(frame, frames = REPORT, calls_ns = parts(), "metal feed parts");
}

/// Every part's calls and nanoseconds a call since the last time, as text.
pub(crate) fn parts() -> String {
    let mut out = String::new();
    let (unmapped, grown) = super::memory::epochs();
    let _ = write!(out, "unmapped={unmapped} grown={grown} buffers={} ", crate::shadow::lookup_epoch());
    for (name, (calls, spent)) in PARTS.iter().zip(&PART_SPENT) {
        let calls = calls.swap(0, Relaxed);
        let _ = write!(out, "{name}={calls}/{} ", nanoseconds(spent.swap(0, Relaxed)) / calls.max(1));
    }
    out
}

/// Where one kind of encoder follows another in a stream, by the barrier the
/// title's commands put between their work: which waits the title asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Work {
    Render,
    Compute,
    Transfer,
}
const WORKS: [&str; 3] = ["render", "compute", "transfer"];
/// No barrier, one with nothing for render work, one for fragment work only, a
/// full one.
const WAITS: [&str; 4] = ["none", "no_render", "fragment", "all"];
static EDGES: [[[AtomicU64; WAITS.len()]; WORKS.len()]; WORKS.len()] =
    [const { [const { [const { AtomicU64::new(0) }; WAITS.len()] }; WORKS.len()] }; WORKS.len()];

fn edges(words: &[u64], mut found: impl FnMut(Work, Work, usize)) {
    use super::Stream;
    let (mut at, mut last, mut wait, mut in_pass) = (0usize, None, 0usize, false);
    while let Some(&header) = words.get(at) {
        let len = (header >> 16 & 0xffff) as usize;
        if len == 0 {
            return;
        }
        at += len;
        let work = match header & 0xffff {
            2 => {
                let this = if header & Stream::BARRIER_NO_RENDER_BIT != 0 {
                    1
                } else if header & Stream::BARRIER_RENDER_FRAG_ONLY_BIT != 0 {
                    2
                } else {
                    3
                };
                wait = wait.max(this);
                continue;
            }
            5 => {
                in_pass = true;
                Work::Render
            }
            6 => {
                in_pass = false;
                continue;
            }
            1 => Work::Compute,
            21 if !in_pass => Work::Compute,
            3 | 4 | 17 | 18 | 20 | 23 | 25 | 26 | 29 | 32 | 33 => Work::Transfer,
            _ => continue,
        };
        if last.is_some_and(|l| l != work || work == Work::Render) {
            found(last.unwrap_or(work), work, wait);
        }
        (last, wait) = (Some(work), 0);
    }
}

/// Where the bridge ends a compute encoder so that an indirect dispatch reads
/// arguments written earlier in it: as it does now, any write and any barrier
/// that may order arguments, in either order. Then only where such a barrier
/// follows a write. Then only where it also names no other buffer.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
struct ArgumentCuts {
    either_order: u64,
    after_write: u64,
    same_buffer: u64,
    indirect: u64,
}
static CUTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

fn argument_cuts(words: &[u64]) -> ArgumentCuts {
    use super::Stream;
    #[derive(Default)]
    struct Encoder {
        wrote: bool,
        barrier: bool,
        ordered: Vec<u64>,
        all: bool,
    }
    let mut out = ArgumentCuts::default();
    let (mut at, mut in_pass) = (0usize, false);
    // One state for each rule, as a cut starts a new encoder.
    let mut rules: [Encoder; 3] = Default::default();
    while let Some(&header) = words.get(at) {
        let len = (header >> 16 & 0xffff) as usize;
        if len == 0 || at + len > words.len() {
            break;
        }
        let operands = &words[at + 1..at + len];
        at += len;
        let writes = header & Stream::DISPATCH_HAS_WRITE_MASK_BIT == 0
            || header & (Stream::DISPATCH_WRITE_BUF_BIT | Stream::DISPATCH_WRITE_TEX_BIT | Stream::DISPATCH_WRITE_TYPED_BIT) != 0;
        match header & 0xffff {
            2 if header & Stream::BARRIER_NO_INDIRECT_BIT == 0 => {
                for rule in &mut rules {
                    rule.barrier = true;
                    if rule.wrote {
                        rule.all |= operands.is_empty();
                        rule.ordered.extend_from_slice(operands);
                    }
                }
            }
            5 => (in_pass, rules) = (true, Default::default()),
            6 => in_pass = false,
            1 => rules.iter_mut().for_each(|rule| rule.wrote |= writes),
            21 if !in_pass && operands.first() == Some(&2) => {
                out.indirect += 1;
                let cuts = [
                    rules[0].wrote && rules[0].barrier,
                    rules[1].all || !rules[1].ordered.is_empty(),
                    rules[2].all || rules[2].ordered.contains(&operands[1]),
                ];
                for ((cut, rule), count) in
                    cuts.into_iter().zip(&mut rules).zip([&mut out.either_order, &mut out.after_write, &mut out.same_buffer])
                {
                    if cut {
                        *count += 1;
                        *rule = Default::default();
                    }
                    rule.wrote |= writes;
                }
            }
            _ => {}
        }
    }
    out
}

/// Counts the edges of a stream about to be encoded.
pub(crate) fn count_edges(words: &[u64]) {
    if on() {
        let cuts = argument_cuts(words);
        for (sum, n) in CUTS.iter().zip([cuts.indirect, cuts.either_order, cuts.after_write, cuts.same_buffer]) {
            sum.fetch_add(n, Relaxed);
        }
        edges(words, |from, to, wait| {
            EDGES[from as usize][to as usize][wait].fetch_add(1, Relaxed);
        });
    }
}

fn report_edges(frame: u64) {
    let mut out = String::new();
    for (from, row) in WORKS.iter().zip(&EDGES) {
        for (to, waits) in WORKS.iter().zip(row) {
            let counts: Vec<u64> = waits.iter().map(|c| c.swap(0, Relaxed)).collect();
            if counts.iter().any(|&c| c != 0) {
                let _ = write!(out, "{from}>{to}:");
                for (wait, n) in WAITS.iter().zip(counts) {
                    let _ = write!(out, "{wait}={:.1},", n as f64 / REPORT as f64);
                }
                out.push(' ');
            }
        }
    }
    let [indirect, either_order, after_write, same_buffer] = CUTS.each_ref().map(|c| c.swap(0, Relaxed) / REPORT);
    tracing::info!(
        frame, frames = REPORT, a_frame = out.trim_end(), indirect, either_order, after_write, same_buffer,
        "metal feed edges"
    );
}

fn report(frame: u64) {
    if !frame.is_multiple_of(REPORT) {
        return;
    }
    report_parts(frame);
    report_edges(frame);
    let mut out = String::new();
    for (name, (calls, ticks)) in NAMES.iter().zip(&SPENT) {
        let _ = write!(out, "{name}={}/{} ", calls.swap(0, Relaxed), nanoseconds(ticks.swap(0, Relaxed)) / 1000);
    }
    tracing::info!(frame, frames = REPORT, calls_us = out.trim_end(), "metal feed phases");
}

static EVENTS: Mutex<(Vec<Event>, u64)> = Mutex::new((Vec::new(), 0));
static KEEPING: AtomicBool = AtomicBool::new(false);

/// 1 keeps two frames in twelve, 2 every frame.
fn level() -> u8 {
    static LEVEL: OnceLock<u8> = OnceLock::new();
    *LEVEL.get_or_init(|| match std::env::var("MACBOX_METAL_FEED_TRACE").as_deref() {
        Ok("1") => 1,
        Ok("2") => 2,
        _ => 0,
    })
}

pub(crate) fn on() -> bool {
    level() != 0
}

/// An event that ends when this goes: what a title's loading threads wait for.
pub struct Loading {
    kind: char,
    from: u64,
    pub more: [u64; 3],
}

impl Loading {
    pub fn new(kind: char, more: [u64; 3]) -> Self {
        Self { kind, from: now(), more }
    }
}

impl Drop for Loading {
    fn drop(&mut self) {
        if self.from != 0 {
            note(self.kind, self.from, self.more);
        }
    }
}

/// The performance counter, in 100 ns ticks under Wine. 0 when off.
pub(crate) fn now() -> u64 {
    if !on() {
        return 0;
    }
    #[cfg(windows)]
    {
        let mut count = 0;
        // SAFETY: a valid out pointer.
        unsafe { windows_sys::Win32::System::Performance::QueryPerformanceCounter(&mut count) };
        count as u64
    }
    #[cfg(not(windows))]
    {
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        START.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64 / 100 + 1
    }
}

fn thread() -> u32 {
    #[cfg(windows)]
    // SAFETY: no arguments.
    unsafe {
        windows_sys::Win32::System::Threading::GetCurrentThreadId()
    }
    #[cfg(not(windows))]
    0
}

/// Records an event that began at `from` and ends now.
pub(crate) fn note(kind: char, from: u64, more: [u64; 3]) {
    if !on() || !KEEPING.load(Relaxed) {
        return;
    }
    let event = Event { kind, thread: thread(), from, to: now(), more };
    let mut events = EVENTS.lock().unwrap_or_else(|e| e.into_inner());
    if events.0.len() < CAP {
        events.0.push(event);
    } else {
        events.1 += 1;
    }
}

/// Whether events after the present of `frame` are kept.
fn kept(frame: u64) -> bool {
    frame % PERIOD < KEPT
}

fn text(events: &[Event]) -> (u64, String) {
    let base = events.iter().map(|e| e.from).filter(|&t| t != 0).min().unwrap_or(0);
    let mut out = String::with_capacity(events.len() * 40);
    for e in events {
        let from = e.from.saturating_sub(base);
        let _ = write!(out, "{}:{}:{}:{}", e.kind, e.thread, from, e.to.saturating_sub(base));
        for v in e.more {
            let _ = write!(out, ":{v}");
        }
        out.push(';');
    }
    (base, out)
}

/// At the title's present of `frame`: writes the events kept since the last
/// one and decides whether the next frame's are.
pub(crate) fn present(frame: u64) {
    if !on() {
        return;
    }
    report(frame);
    let keep = level() == 2 || kept(frame);
    let was = KEEPING.swap(keep, Relaxed);
    if !was {
        return;
    }
    let (events, dropped) = std::mem::take(&mut *EVENTS.lock().unwrap_or_else(|e| e.into_inner()));
    let (base, events) = text(&events);
    tracing::info!(frame, base, dropped, events, "metal feed");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_consecutive_frames_are_kept_in_each_period() {
        let kept: Vec<u64> = (0..2 * PERIOD).filter(|&f| kept(f)).collect();
        assert_eq!(kept, [0, 1, PERIOD, PERIOD + 1]);
    }

    #[test]
    fn events_are_written_from_the_earliest_start() {
        let events = [
            Event { kind: 'E', thread: 7, from: 1_050, to: 1_080, more: [1, 2, 3] },
            Event { kind: 'L', thread: 9, from: 1_000, to: 1_040, more: [0, 5, 0] },
        ];
        assert_eq!(text(&events), (1_000, "E:7:50:80:1:2:3;L:9:0:40:0:5:0;".into()));
        assert_eq!(text(&[]), (0, String::new()));
    }

    #[test]
    #[ignore = "a benchmark"]
    fn bench_clocks() {
        const N: u64 = 200_000;
        for _ in 0..2 {
            let t = std::time::Instant::now();
            for _ in 0..N {
                std::hint::black_box(std::time::Instant::now());
            }
            let instant = t.elapsed().as_nanos() as f64 / N as f64;
            let t = std::time::Instant::now();
            for _ in 0..N {
                std::hint::black_box(cycles());
            }
            let cycles_ns = t.elapsed().as_nanos() as f64 / N as f64;
            let (from, c) = (std::time::Instant::now(), cycles());
            std::thread::sleep(std::time::Duration::from_millis(50));
            let rate = (cycles() - c) as f64 / from.elapsed().as_nanos() as f64;
            println!("Instant::now {instant:.0} ns, cycle counter {cycles_ns:.0} ns, {rate:.3} counts a ns");
        }
    }

    #[test]
    fn a_cut_for_arguments_needs_a_barrier_after_a_write() {
        use super::super::Stream;
        let head = |kind: u64, operands: &[u64], flags: u64| {
            let mut words = vec![kind | (operands.len() as u64 + 1) << 16 | flags];
            words.extend_from_slice(operands);
            words
        };
        let writes = Stream::DISPATCH_HAS_WRITE_MASK_BIT | Stream::DISPATCH_WRITE_BUF_BIT;
        let write = head(1, &[0; 11], writes);
        let read = head(1, &[0; 11], Stream::DISPATCH_HAS_WRITE_MASK_BIT);
        let indirect = |buffer: u64| head(21, &[2, buffer, 0, 12, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], writes);
        let barrier = head(2, &[], 0);
        let texture_barrier = head(2, &[], Stream::BARRIER_NO_INDIRECT_BIT);
        let named = head(2, &[7], 0);
        let of = |parts: &[&Vec<u64>]| {
            let c = argument_cuts(&parts.iter().flat_map(|p| p.iter().copied()).collect::<Vec<_>>());
            [c.indirect, c.either_order, c.after_write, c.same_buffer]
        };
        assert_eq!(of(&[&write, &barrier, &indirect(7)]), [1, 1, 1, 1]);
        assert_eq!(of(&[&barrier, &write, &indirect(7)]), [1, 1, 0, 0]);
        assert_eq!(of(&[&read, &barrier, &indirect(7)]), [1, 0, 0, 0]);
        assert_eq!(of(&[&write, &texture_barrier, &indirect(7)]), [1, 0, 0, 0]);
        assert_eq!(of(&[&write, &named, &indirect(7)]), [1, 1, 1, 1]);
        assert_eq!(of(&[&write, &named, &indirect(8)]), [1, 1, 1, 0]);
        // A cut starts an encoder with nothing written or ordered.
        assert_eq!(of(&[&write, &barrier, &indirect(7), &indirect(7)]), [2, 1, 1, 1]);
        assert_eq!(of(&[&write, &barrier, &indirect(7), &barrier, &indirect(7)]), [2, 2, 2, 2]);
        assert_eq!(of(&[&write, &barrier, &head(5, &[0; 52], 0), &head(6, &[], 0), &indirect(7)]), [1, 0, 0, 0]);
    }

    #[test]
    fn edges_name_the_barrier_between_two_encoders() {
        use super::super::Stream;
        let op = |kind: u64, len: u64| std::iter::once(kind | len << 16).chain((1..len).map(|_| 0)).collect::<Vec<_>>();
        let barrier = |flags| vec![Stream::BARRIER_WORD | flags];
        let words = [
            op(1, 12), barrier(0), op(1, 12), // the same encoder
            op(5, 3), op(21, 4), op(6, 1), // nothing between
            barrier(Stream::BARRIER_RENDER_FRAG_ONLY_BIT), op(5, 3), op(6, 1),
            barrier(Stream::BARRIER_NO_RENDER_BIT), op(21, 4),
            op(3, 6), barrier(0), op(5, 3),
        ]
        .concat();
        let mut got = Vec::new();
        edges(&words, |a, b, wait| got.push((a, b, WAITS[wait])));
        use Work::*;
        assert_eq!(
            got,
            [
                (Compute, Render, "none"),
                (Render, Render, "fragment"),
                (Render, Compute, "no_render"),
                (Compute, Transfer, "none"),
                (Transfer, Render, "all"),
            ]
        );
    }

    #[test]
    fn off_records_nothing() {
        // The switch is not set in the test run.
        assert_eq!(now(), 0);
        note('E', 0, [0; 3]);
        assert!(EVENTS.lock().unwrap().0.is_empty());
    }
}
