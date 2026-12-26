//! The lanes of [`super::fast_lanes`] side by side in vector registers.
//!
//! The schedule is the same, round for round. A lane's payload step (take the
//! latched byte, decode a symbol, ask for a byte) is the same few operations
//! whatever its state, so sixteen of them run at once under masks; only the
//! table lookups and multiplications go lane by lane. Nothing in a round
//! branches on the data. The steps that are not payload steps (the ends of
//! fragments and their headers) are rare and leave the vectors ([`Lanes::rare`]).

use super::{Error, LOW, MODELS, Row, Tables};
use std::arch::asm;
use std::arch::x86_64::*;

/// Rounds between two refills of [`Lanes::near`], below its largest value.
const BATCH: usize = 254;

/// What a round changes only for a lane that starts or ends a fragment.
#[derive(Clone, Copy)]
struct Slow {
    /// Symbol bits - 1 at the full alphabet.
    width: u8,
    /// 0 header, 1 length (low byte), 2 length high byte, 3 payload.
    phase: u8,
    long: bool,
    reset: bool,
    /// The length's low byte, while its high byte is to come.
    low: u32,
    /// Payload bytes left beyond [`Lanes::near`].
    far: u32,
}

/// All lanes, one byte per lane in each vector (states: the low and the high
/// half of eight per vector). Masks are 0 or 0xff. Lanes a layout lacks stay
/// idle.
#[derive(Clone, Copy)]
struct Lanes {
    lo: [__m128i; 2],
    hi: [__m128i; 2],
    /// Payload bytes left, at most 255; the rest is in [`Slow::far`]. 255 in a
    /// lane outside its payload, which always asks for its next byte.
    near: __m128i,
    /// The latched bytes, 0 where none is held.
    latch: __m128i,
    held: __m128i,
    /// Lanes in their payload.
    payload: __m128i,
}

/// Eight lanes' worth of what decoding gives, for all sixteen.
#[derive(Clone, Copy)]
struct Decoded {
    /// The lanes that were to decode a symbol.
    which: __m128i,
    syms: __m128i,
    lo: [__m128i; 2],
    hi: [__m128i; 2],
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn bytes(v: __m128i) -> [u8; 16] {
    let mut out = [0u8; 16];
    // SAFETY: an unaligned store of 16 bytes into a 16-byte array.
    unsafe { _mm_storeu_si128(out.as_mut_ptr().cast(), v) };
    out
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn vector(b: &[u8; 16]) -> __m128i {
    // SAFETY: an unaligned load of 16 bytes from a 16-byte array.
    unsafe { _mm_loadu_si128(b.as_ptr().cast()) }
}

/// `mask` ? `a` : `b`, for masks of whole bytes.
#[inline]
#[target_feature(enable = "sse4.1")]
fn pick(mask: __m128i, a: __m128i, b: __m128i) -> __m128i {
    _mm_blendv_epi8(b, a, mask)
}

/// Whether a mask has any byte set.
#[inline]
#[target_feature(enable = "sse4.1")]
fn any(mask: __m128i) -> bool {
    _mm_cvtsi128_si64(narrow(mask, mask)) != 0
}

// Three instructions by hand. From their intrinsics the compiler makes ones
// that Rosetta translates to three to six times as many (it clamps before it
// packs, and shifts bytes with pslldq).

/// 0 and -1 in 16 bits as bytes.
#[inline]
#[target_feature(enable = "sse4.1")]
fn narrow(mut a: __m128i, b: __m128i) -> __m128i {
    // SAFETY: packs two registers into one.
    unsafe {
        asm!("packsswb {a}, {b}", a = inout(xmm_reg) a, b = in(xmm_reg) b,
            options(pure, nomem, nostack, preserves_flags));
    }
    a
}

/// 16-bit numbers as bytes, 255 for more.
#[inline]
#[target_feature(enable = "sse4.1")]
fn halve(mut a: __m128i, b: __m128i) -> __m128i {
    // SAFETY: packs two registers into one.
    unsafe {
        asm!("packuswb {a}, {b}", a = inout(xmm_reg) a, b = in(xmm_reg) b,
            options(pure, nomem, nostack, preserves_flags));
    }
    a
}

/// Every byte plus the one `N` lanes below it, modulo 256.
#[inline]
#[target_feature(enable = "sse4.1")]
fn add_below<const N: i32>(v: __m128i) -> __m128i {
    let mut moved = v;
    // SAFETY: shifts one register and zeros by whole bytes.
    unsafe {
        asm!("palignr {v}, {zero}, {n}", v = inout(xmm_reg) moved,
            zero = in(xmm_reg) _mm_setzero_si128(), n = const 16 - N,
            options(pure, nomem, nostack, preserves_flags));
    }
    _mm_add_epi8(v, moved)
}

/// The parameters of the buckets of eight slots, field by field.
struct Buckets {
    start: __m128i,
    freq: __m128i,
    recip: __m128i,
    after: __m128i,
}

/// Looks up the slots (each one less, see [`super::Step`]) of `LANES` lanes
/// (4 or 8), one by one.
#[inline]
#[target_feature(enable = "sse4.1")]
fn look_up<const LANES: usize>(rows: &[&Row], slots: __m128i) -> Buckets {
    let (mut each, mut windows) = ([0u16; 8], [0u16; 8]);
    // SAFETY: unaligned stores of 16 bytes into 16-byte arrays.
    unsafe {
        _mm_storeu_si128(each.as_mut_ptr().cast(), slots);
        let to = _mm_srli_epi16::<{ super::WINDOW as i32 }>(slots);
        _mm_storeu_si128(windows.as_mut_ptr().cast(), to);
    }
    let one = |j: usize| {
        // SAFETY: reads of the arrays above, from memory as written: moving
        // sixteen lanes from vector to integer registers costs more.
        let (slot, window) = unsafe {
            (
                std::ptr::read_volatile(&each[j]),
                std::ptr::read_volatile(&windows[j]),
            )
        };
        _mm_cvtsi64_si128(rows[j].step(slot, window) as i64)
    };
    // Two lanes' fields in turn, then four's, then eight's.
    let two = |j: usize| {
        if j < LANES {
            _mm_unpacklo_epi16(one(j), one(j + 1))
        } else {
            _mm_setzero_si128()
        }
    };
    let (a, b, c, d) = (two(0), two(2), two(4), two(6));
    let (a, b) = (_mm_unpacklo_epi32(a, b), _mm_unpackhi_epi32(a, b));
    let (c, d) = (_mm_unpacklo_epi32(c, d), _mm_unpackhi_epi32(c, d));
    Buckets {
        start: _mm_unpacklo_epi64(a, c),
        freq: _mm_unpackhi_epi64(a, c),
        recip: _mm_unpacklo_epi64(b, d),
        after: _mm_unpackhi_epi64(b, d),
    }
}

/// The symbols and the next states of eight lanes, from the halves of their
/// states.
#[inline]
#[target_feature(enable = "sse4.1")]
fn decode(k: &Buckets, slots: __m128i, hi: __m128i) -> (__m128i, __m128i, __m128i) {
    let offset = _mm_sub_epi16(slots, k.start);
    // At most one below the quotient.
    let q = _mm_mulhi_epu16(offset, k.recip);
    let rem = _mm_sub_epi16(offset, _mm_mullo_epi16(q, k.freq));
    // One frequency less, unless that is below 0 and so a large number.
    let least = _mm_min_epu16(rem, _mm_sub_epi16(rem, k.freq));
    let exact = _mm_cmpeq_epi16(least, rem);
    let sym = _mm_add_epi16(_mm_add_epi16(k.after, q), exact);
    let lo = _mm_add_epi16(_mm_mullo_epi16(hi, k.freq), least);
    let carry = _mm_min_epu16(_mm_subs_epu16(least, lo), _mm_set1_epi16(1));
    let hi = _mm_add_epi16(_mm_mulhi_epu16(hi, k.freq), carry);
    (sym, lo, hi)
}

/// [`super::fast_lanes`]. The caller has checked that the CPU has SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(super) fn run<const N: usize, const PER: usize>(
    t: &Tables,
    widths: &[u8],
    blocks: usize,
    src: &[u8],
    chunk: usize,
    records: &mut Vec<u8>,
    mut sink: impl FnMut(&mut Vec<u8>, usize) -> Result<bool, Error>,
) -> Result<(), Error> {
    const { assert!(N <= 16 && (PER == 1 || PER == 2)) };
    let ones = _mm_set1_epi8(-1);
    let zero = _mm_setzero_si128();
    let present = vector(&std::array::from_fn(|j| if j < N { 0xff } else { 0 }));
    let absent = _mm_andnot_si128(present, ones);
    let mut models: [&Row; 16] = [&t.rows[0]; 16];
    let mut l = Lanes {
        lo: [zero; 2],
        hi: [zero; 2],
        near: present,
        latch: zero,
        held: zero,
        payload: zero,
    };
    let mut slow: [Slow; 16] = std::array::from_fn(|j| Slow {
        width: widths.get(j).copied().unwrap_or(0),
        phase: 0,
        long: false,
        reset: false,
        low: 0,
        far: 0,
    });
    // The decoded symbols, where `full`.
    let (mut out, mut full, mut stalled) = (zero, zero, zero);
    let stride = N * PER;
    // Rows are stored 16 bytes at a time, past the end of a 12-byte row.
    let room = chunk * stride + 16;
    let total = blocks * PER;
    let (mut pos, mut next, mut idle) = (0, 0, 0u32);
    let (mut base, mut end) = (0, chunk.min(blocks) * PER);
    // Lanes that have delivered symbol `pos`, and what they delivered.
    let (mut done, mut row) = (absent, zero);
    // Rows of symbols on their way to the records; with two symbols per
    // block, a first one may wait here for the second.
    let mut rows = [[0u8; 16]; BATCH + 2];
    let mut kept = 0;
    let one = _mm_set1_epi16(1);
    let eight = _mm_set1_epi8(8);
    let take_none_after = _mm_set1_epi8(7);
    if records.len() < room {
        records.resize(room, 0);
    }
    while pos < total {
        l.near = refill(l.near, &mut slow);
        let mut at = kept;
        for _ in 0..BATCH.min(end - pos) {
            // Every lane that is not stalled takes its step.
            let go = _mm_andnot_si128(stalled, l.payload);
            // Those with a byte whose state has room for it take it in.
            let ready = _mm_and_si128(l.held, go);
            let ready = [
                _mm_unpacklo_epi8(ready, ready),
                _mm_unpackhi_epi8(ready, ready),
            ];
            let latch = [
                _mm_unpacklo_epi8(l.latch, zero),
                _mm_unpackhi_epi8(l.latch, zero),
            ];
            let read = [0, 1].map(|k| {
                _mm_and_si128(
                    _mm_cmpeq_epi16(_mm_srli_epi16::<8>(l.hi[k]), zero),
                    ready[k],
                )
            });
            let lo = [0, 1].map(|k| {
                let longer = _mm_or_si128(_mm_slli_epi16::<8>(l.lo[k]), latch[k]);
                pick(read[k], longer, l.lo[k])
            });
            let hi = [0, 1].map(|k| {
                let up = _mm_slli_epi16::<8>(l.hi[k]);
                let longer = _mm_or_si128(up, _mm_srli_epi16::<8>(l.lo[k]));
                pick(read[k], longer, l.hi[k])
            });
            let read = narrow(read[0], read[1]);
            l.near = _mm_add_epi8(l.near, read);
            l.held = _mm_andnot_si128(read, l.held);
            l.latch = _mm_andnot_si128(read, l.latch);
            // Decode every lane, wanted or not.
            let slots = lo.map(|lo| _mm_sub_epi16(lo, one));
            let k = [
                look_up::<8>(&models[..8], slots[0]),
                if N == 16 {
                    look_up::<8>(&models[8..], slots[1])
                } else {
                    look_up::<4>(&models[8..], slots[1])
                },
            ];
            let (s0, lo0, hi0) = decode(&k[0], slots[0], hi[0]);
            let (s1, lo1, hi1) = decode(&k[1], slots[1], hi[1]);
            let tops = halve(_mm_srli_epi16::<8>(hi[0]), _mm_srli_epi16::<8>(hi[1]));
            let mut d = Decoded {
                which: _mm_andnot_si128(_mm_cmpeq_epi8(tops, zero), go),
                syms: halve(s0, s1),
                lo: [lo0, lo1],
                hi: [hi0, hi1],
            };
            // Slot 0, and slots of windows with several buckets.
            let odd = _mm_and_si128(
                d.which,
                narrow(
                    _mm_cmpeq_epi16(k[0].freq, zero),
                    _mm_cmpeq_epi16(k[1].freq, zero),
                ),
            );
            // Lanes at the end of a fragment, and lanes with a header byte.
            let spent = _mm_cmpeq_epi8(l.near, zero);
            let rare = |which: __m128i| {
                let ends = _mm_andnot_si128(which, _mm_and_si128(spent, l.payload));
                _mm_andnot_si128(
                    stalled,
                    _mm_or_si128(ends, _mm_andnot_si128(l.payload, l.held)),
                )
            };
            let seldom = any(_mm_or_si128(odd, rare(d.which)));
            if seldom && any(odd) {
                d = decode_odd(odd, &models, lo, hi, d);
            }
            let wide = [
                _mm_unpacklo_epi8(d.which, d.which),
                _mm_unpackhi_epi8(d.which, d.which),
            ];
            let lo = [0, 1].map(|k| pick(wide[k], d.lo[k], lo[k]));
            let hi = [0, 1].map(|k| pick(wide[k], d.hi[k], hi[k]));
            let rare = rare(d.which);
            if seldom && any(rare) {
                l = step_rare(rare, l, lo, hi, &mut slow, t, &mut models);
            } else {
                (l.lo, l.hi) = (lo, hi);
            }
            out = pick(d.which, d.syms, out);
            full = _mm_or_si128(full, d.which);
            // The first 8 asking lanes that are not waiting take a byte each;
            // a lane that asks after the 8th has to wait a round.
            let need = _mm_andnot_si128(_mm_or_si128(l.held, _mm_cmpeq_epi8(l.near, zero)), ones);
            let waiting = _mm_and_si128(full, done);
            let asking = _mm_andnot_si128(waiting, need);
            // Masks count as -1: minus the asking lanes up to each lane.
            let count = add_below::<8>(add_below::<4>(add_below::<2>(add_below::<1>(asking))));
            // The byte each asking lane takes, 0xff in the other lanes.
            let nth = _mm_xor_si128(_mm_and_si128(count, asking), ones);
            let asked = (_mm_extract_epi8::<15>(count) as u32).wrapping_neg() & 0xff;
            let mut taken = asked.min(8) as usize;
            let mut takes = _mm_cmpeq_epi8(_mm_min_epu8(nth, take_none_after), nth);
            let mut refused = _mm_andnot_si128(takes, asking);
            let input;
            if let Some(eight) = src.get(next..next + 8) {
                // SAFETY: an unaligned load of the 8 bytes of `eight`.
                input = unsafe { _mm_loadl_epi64(eight.as_ptr().cast()) };
            } else {
                // Past the end nothing arrives.
                let rest = src.get(next..).unwrap_or(&[]);
                let mut last = [0u8; 16];
                last[..rest.len()].copy_from_slice(rest);
                input = vector(&last);
                let there = _mm_set1_epi8(rest.len() as i8);
                takes = _mm_and_si128(takes, _mm_cmpgt_epi8(_mm_min_epu8(there, eight), nth));
                refused = zero;
                taken = taken.min(rest.len());
            }
            next += taken;
            l.latch = _mm_or_si128(l.latch, _mm_shuffle_epi8(input, nth));
            l.held = _mm_or_si128(l.held, takes);
            stalled = _mm_or_si128(waiting, refused);
            // Deliveries.
            let given = _mm_andnot_si128(stalled, full);
            row = pick(given, out, row);
            full = _mm_andnot_si128(given, full);
            done = _mm_or_si128(done, given);
            // SAFETY: `at` is at most one waiting row and one row per round of the batch.
            unsafe { _mm_storeu_si128(rows.get_unchecked_mut(at).as_mut_ptr().cast(), row) };
            let halves = _mm_cmpeq_epi64(done, ones);
            let complete = _mm_and_si128(halves, _mm_shuffle_epi32::<0x4e>(halves));
            done = _mm_or_si128(_mm_andnot_si128(complete, done), absent);
            let complete = _mm_cvtsi128_si64(complete) as usize;
            at = at.wrapping_sub(complete);
            // A lane that can go on without input delivers within a few rounds.
            idle = if taken | complete == 0 { idle + 1 } else { 0 };
            if idle > 64 {
                return Err(Error("the stream ends early or is corrupt"));
            }
        }
        // The batch's rows to their records.
        let first = (pos - base) / PER;
        pos += at - kept;
        let whole = at / PER;
        let out = &mut records[first * stride..][..whole * stride + 16];
        for b in 0..whole {
            let to = out[b * stride..][..if PER == 1 { 16 } else { stride }].as_mut_ptr();
            if PER == 1 {
                // SAFETY: 16 bytes were just checked at `to`.
                unsafe { _mm_storeu_si128(to.cast(), vector(&rows[b])) };
            } else {
                let (one, two) = (vector(&rows[2 * b]), vector(&rows[2 * b + 1]));
                // SAFETY: `stride` (24 or 32) bytes were just checked at `to`.
                unsafe {
                    _mm_storeu_si128(to.cast(), _mm_unpacklo_epi8(one, two));
                    let high = _mm_unpackhi_epi8(one, two);
                    if N == 16 {
                        _mm_storeu_si128(to.add(16).cast(), high);
                    } else {
                        _mm_storel_epi64(to.add(16).cast(), high);
                    }
                }
            }
        }
        kept = at - whole * PER;
        if kept > 0 {
            rows[0] = rows[at - 1];
        }
        if pos == end {
            if !sink(records, (end - base) / PER)? {
                return Ok(());
            }
            if records.len() < room {
                records.resize(room, 0);
            }
            base = end;
            end = (end + chunk * PER).min(total);
        }
    }
    Ok(())
}

/// The lanes in `which` over again, one by one: they have slot 0, which no
/// symbol owns, or one whose bucket the lookup does not give. A state of
/// exactly 2^24 is not to be decoded after all.
#[cold]
#[inline(never)]
#[target_feature(enable = "sse4.1")]
fn decode_odd(
    which: __m128i,
    models: &[&Row; 16],
    lo: [__m128i; 2],
    hi: [__m128i; 2],
    mut d: Decoded,
) -> Decoded {
    let which = bytes(which);
    let (lo, hi) = (halves(lo), halves(hi));
    let (mut to_lo, mut to_hi) = (halves(d.lo), halves(d.hi));
    let (mut done, mut out) = (bytes(d.which), bytes(d.syms));
    for j in 0..16 {
        if which[j] == 0 {
            continue;
        }
        let x = u32::from(hi[j]) << 16 | u32::from(lo[j]);
        if x == LOW {
            done[j] = 0;
            continue;
        }
        let (sym, next) = models[j].decode(x);
        out[j] = sym as u8;
        (to_lo[j], to_hi[j]) = (next as u16, (next >> 16) as u16);
    }
    (d.which, d.syms) = (vector(&done), vector(&out));
    (d.lo, d.hi) = (vectors(&to_lo), vectors(&to_hi));
    d
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn halves(v: [__m128i; 2]) -> [u16; 16] {
    let mut out = [0u16; 16];
    for (v, out) in v.iter().zip(out.as_chunks_mut::<8>().0) {
        // SAFETY: an unaligned store of 16 bytes into eight u16.
        unsafe { _mm_storeu_si128(out.as_mut_ptr().cast(), *v) };
    }
    out
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn vectors(h: &[u16; 16]) -> [__m128i; 2] {
    // SAFETY: unaligned loads of 16 bytes each from 32 bytes.
    unsafe {
        let p = h.as_ptr().cast::<__m128i>();
        [_mm_loadu_si128(p), _mm_loadu_si128(p.add(1))]
    }
}

/// Tops [`Lanes::near`] up from [`Slow::far`], for [`BATCH`] rounds of at most
/// one byte each.
#[target_feature(enable = "sse4.1")]
fn refill(near: __m128i, slow: &mut [Slow; 16]) -> __m128i {
    let mut near = bytes(near);
    for (near, slow) in near.iter_mut().zip(slow) {
        let more = slow.far.min(u32::from(u8::MAX - *near));
        slow.far -= more;
        *near += more as u8;
    }
    vector(&near)
}

/// The steps of the lanes in `which` that are not plain payload steps: a
/// fragment that ends, or a header byte. `l` has the states before the round,
/// `lo` and `hi` those after it.
#[cold]
#[inline(never)]
#[target_feature(enable = "sse4.1")]
fn step_rare<'t>(
    which: __m128i,
    l: Lanes,
    lo: [__m128i; 2],
    hi: [__m128i; 2],
    slow: &mut [Slow; 16],
    t: &'t Tables,
    models: &mut [&'t Row; 16],
) -> Lanes {
    let which = bytes(which);
    let (before_lo, before_hi) = (halves(l.lo), halves(l.hi));
    let (mut lo, mut hi) = (halves(lo), halves(hi));
    let (mut near, mut payload) = (bytes(l.near), bytes(l.payload));
    let (mut held, mut latch) = (bytes(l.held), bytes(l.latch));
    for j in 0..16 {
        if which[j] == 0 {
            continue;
        }
        let slow = &mut slow[j];
        if slow.phase == 3 {
            // The fragment ends; a byte read in this step does not reach the
            // carried state. (`near` is topped up before it runs out.)
            (lo[j], hi[j]) = if slow.reset {
                (0, 0)
            } else {
                (before_lo[j], before_hi[j])
            };
            slow.phase = 0;
            payload[j] = 0;
            near[j] = 255;
            continue;
        }
        let b = u32::from(latch[j]);
        (latch[j], held[j]) = (0, 0);
        let left = match slow.phase {
            0 => {
                // The top two bits shrink the alphabet.
                let group = u32::from(slow.width).wrapping_sub(b >> 6);
                let model = group.wrapping_mul(16).wrapping_add(b & 15);
                models[j] = &t.rows[model as usize & (MODELS - 1)];
                slow.reset = b & 0x10 != 0;
                slow.long = b & 0x20 != 0;
                slow.phase = 1;
                continue;
            }
            1 if slow.long => {
                slow.low = b;
                slow.phase = 2;
                continue;
            }
            1 => b + 1,
            _ => (b << 8 | slow.low) + 257,
        };
        slow.phase = 3;
        payload[j] = 0xff;
        near[j] = left.min(255) as u8;
        slow.far = left - left.min(255);
    }
    Lanes {
        lo: vectors(&lo),
        hi: vectors(&hi),
        near: vector(&near),
        latch: vector(&latch),
        held: vector(&held),
        payload: vector(&payload),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[target_feature(enable = "sse4.1")]
    fn eight(row: &Row, lo: [u16; 8], hi: u16) -> [Option<(u32, u32)>; 8] {
        let both = |v: [u16; 8]| vectors(&std::array::from_fn(|k| v[k % 8]))[0];
        let slots = _mm_sub_epi16(both(lo), _mm_set1_epi16(1));
        let k = look_up::<8>(&[row; 8], slots);
        let (sym, lo, hi) = decode(&k, slots, both([hi; 8]));
        let [sym, lo, hi, freq] = [sym, lo, hi, k.freq].map(|v| halves([v; 2]));
        std::array::from_fn(|k| {
            let next = u32::from(hi[k]) << 16 | u32::from(lo[k]);
            (freq[k] != 0).then_some((sym[k].into(), next))
        })
    }

    /// The decode in 16 bits gives what [`Row::decode`] does for every model
    /// and slot, or leaves the slot to it: always slot 0, few others.
    #[test]
    fn decodes_in_16_bits_match_for_every_slot() {
        if !is_x86_feature_detected!("sse4.1") {
            return;
        }
        let t = Tables::builtin().unwrap();
        for (model, row) in t.rows.iter().enumerate() {
            let mut left = 0;
            for hi in [0x100u16, 0x1234, 0xffff] {
                for first in (0..=0xffffu16).step_by(8) {
                    let lo = std::array::from_fn(|k| first + k as u16);
                    // SAFETY: the CPU has SSE4.1.
                    let got = unsafe { eight(row, lo, hi) };
                    for (lo, got) in lo.into_iter().zip(got) {
                        let want = row.decode(u32::from(hi) << 16 | u32::from(lo));
                        if lo == 0 || got.is_none() {
                            assert!(got.is_none(), "model {model}: slot 0 decoded");
                            left += 1;
                            continue;
                        }
                        assert_eq!(got, Some(want), "model {model}, slot {lo}, high {hi:#x}");
                    }
                }
            }
            assert!(left <= 3 * 200, "model {model} leaves {left} slots");
        }
    }
}
