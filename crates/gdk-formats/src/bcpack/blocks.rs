//! BC1, BC3, BC4, BC5 and BC7 blocks from their records, as [`super::plain`]
//! and [`super::bc7`] rebuild them, with whole blocks in registers.
//!
//! A block refers to blocks up to 255 back, before the first block to the
//! dictionary, or to nothing. Here all three are one array ([`Past`]): the
//! dictionary lies in front of block 0, last entry first, and a block's own
//! entry is zero until it is written, so a reference is a plain subtraction.

use super::{ANCHOR2, ANCHOR3A, ANCHOR3B, BC7_INDEX, DICTIONARY, Error, HISTORY, Plain, Tables};
use std::arch::x86_64::*;

/// The format's constants in this module's terms.
pub(super) struct Constants {
    /// Indexed by BC number: a dictionary, oldest (furthest back) first.
    plain: [Vec<PastPlain>; 6],
    /// Rank tables with their fields side by side.
    rank1: [u16; 256],
    rank3a: [u8; 64],
    rank3c: [u16; 256],
    rank4: [u8; 64],
    rank5: [u8; 64],
    /// None if a table holds what the format does not have.
    seven: Option<(Vec<Control>, Vec<Past7>)>,
}

/// Endpoints as in [`Plain`]; indices side by side, 3 bits each (two sets) or
/// 2 bits each (the second set).
#[derive(Clone, Copy, Default)]
#[repr(C, align(32))]
struct PastPlain {
    ep: u64,
    ix: [u64; 2],
}

/// A BC7 block: endpoints (rows of R0 R1 G0 G1 B0 B1 A0 A1) and indices, each
/// in the top bits of its byte.
#[derive(Clone, Copy, Default)]
#[repr(C, align(64))]
struct Past7 {
    ep: [u8; 24],
    subsets: u64,
    ix: [[u8; 16]; 2],
}

/// What a BC7 control word means for the block.
#[derive(Clone, Copy)]
#[repr(C, align(64))]
struct Control {
    /// Per channel (two bytes) 2^(8 - bits), for two rows.
    shift: [u16; 8],
    /// The endpoint bits of rows 0 and 1, and of row 2.
    keep: [[u8; 16]; 2],
    /// Per index set 2^(4 - bits), and the index bits.
    ix_shift: [[u16; 8]; 2],
    ix_keep: [[u8; 16]; 2],
    /// 8 for a code that is not in use.
    mode: u8,
    subsets: u8,
    part: u8,
    rotation: u8,
    selection: u8,
    /// Of the indices written together, the bits the subsets after the first
    /// leave out, once those before are left out.
    drop: [u8; 2],
}

fn control(word: u16) -> Option<Control> {
    let mode = usize::from(word & 7);
    let subsets = usize::from((word & 0xff) >> 6);
    if word != 0 && subsets != [3, 2, 3, 2, 1, 1, 1, 2][mode] {
        return None;
    }
    let precision = super::bc7_precision(word);
    let part = usize::from(word >> 8 & 63);
    let keep = |rows: std::ops::Range<usize>| {
        std::array::from_fn(|k| {
            let row = rows.start + k / 8;
            if row < subsets.min(rows.end) {
                !(0xffu32 >> precision[k % 8 / 2]) as u8
            } else {
                0
            }
        })
    };
    let bits = BC7_INDEX[mode];
    let mut anchors = match subsets {
        2 => [ANCHOR2[part], 0],
        3 => [ANCHOR3A[part], ANCHOR3B[part]],
        _ => [0; 2],
    };
    if subsets == 3 {
        anchors.sort();
    }
    let drop = |n: usize| (anchors[n] * bits[0] + bits[0]).saturating_sub(2 + n as u8);
    Some(Control {
        shift: std::array::from_fn(|k| 1 << (8 - precision[k % 4])),
        keep: [keep(0..2), keep(2..3)],
        ix_shift: bits.map(|b| [1 << (4 - b); 8]),
        ix_keep: bits.map(|b| [!(0xffu32 >> b) as u8; 16]),
        mode: if word == 0 { 8 } else { mode as u8 },
        subsets: subsets as u8,
        part: part as u8,
        rotation: super::rotation(word) as u8,
        selection: (word >> 5 & 1) as u8,
        drop: [drop(0), drop(1)],
    })
}

/// Fields of `bits` bits side by side, the first lowest.
fn beside(fields: &[u8], bits: usize) -> u64 {
    let one = |(k, &v): (usize, &u8)| u64::from(v) << (bits * k);
    fields.iter().enumerate().map(one).fold(0, |a, b| a | b)
}

impl Constants {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        dictionaries: [&[Plain]; 4],
        ranks2: [&[u8; 256]; 2],
        ranks3: [&[u8; 64]; 3],
        ctrl7: &[u16; 512],
        bc7: &[(super::Bc7Ep, super::Bc7Ix)],
    ) -> Constants {
        let mut plain: [Vec<PastPlain>; 6] = Default::default();
        for (bc, dictionary) in [1, 3, 4, 5].into_iter().zip(dictionaries) {
            plain[bc] = dictionary
                .iter()
                .rev()
                .map(|p| PastPlain {
                    ep: u64::from_le_bytes(p.ep),
                    ix: match bc {
                        1 => [0, beside(&p.ix[..16], 2)],
                        3 => [beside(&p.ix[..16], 3), beside(&p.ix[16..], 2)],
                        _ => [beside(&p.ix[..16], 3), beside(&p.ix[16..], 3)],
                    },
                })
                .collect();
        }
        // A quad's four 2-bit fields are two pixels each of two rows of four.
        let quads = |r: &[u8; 256]| r.map(|v| u16::from(v & 15) | u16::from(v >> 4) << 8);
        let pairs = |r: &[u8; 64]| r.map(|v| v & 7 | (v >> 4 & 7) << 3);
        let controls: Option<Vec<Control>> = ctrl7.iter().map(|&word| control(word)).collect();
        let fits = |ix: &super::Bc7Ix| ix.bits[0] <= 8 && ix.bits[1] <= 8;
        let past = |(ep, ix): &(super::Bc7Ep, super::Bc7Ix)| Past7 {
            ep: std::array::from_fn(|k| (ep.rows[k / 8][k % 8] >> 8) as u8),
            subsets: u64::from(ep.ctrl & 0xff) >> 6,
            ix: std::array::from_fn(|set| match ix.bits[set] {
                0 => [0; 16],
                bits => ix.ix[set].map(|v| ((v as u16) << (16 - bits) >> 8) as u8),
            }),
        };
        let seven = match controls {
            Some(c) if bc7.iter().all(|(_, ix)| fits(ix)) => {
                Some((c, bc7.iter().rev().map(past).collect()))
            }
            _ => None,
        };
        Constants {
            plain,
            rank1: quads(ranks2[0]),
            rank3a: pairs(ranks3[0]),
            rank3c: quads(ranks2[1]),
            rank4: pairs(ranks3[1]),
            rank5: pairs(ranks3[2]),
            seven,
        }
    }
}

/// The blocks a block can refer to: the last 256 in front of `at`, and as many
/// to come.
struct Past<T> {
    blocks: Box<[T]>,
    at: usize,
}

impl<T: Copy + Default> Past<T> {
    fn new(dictionary: &[T]) -> Past<T> {
        let mut blocks = vec![T::default(); 2 * HISTORY].into_boxed_slice();
        blocks[HISTORY - DICTIONARY..HISTORY].copy_from_slice(dictionary);
        Past {
            blocks,
            at: HISTORY,
        }
    }

    /// Makes room for the next block; its own entry is all zero.
    #[inline(always)]
    fn next(&mut self) -> usize {
        if self.at == self.blocks.len() {
            self.blocks.copy_within(HISTORY.., 0);
            self.at = HISTORY;
        }
        let at = self.at;
        self.blocks[at] = T::default();
        self.at += 1;
        at
    }

    /// The entry `back` blocks before `at`, which [`Past::next`] gave.
    #[inline(always)]
    fn get(&self, at: usize, back: u8) -> &T {
        &self.blocks[at - usize::from(back)]
    }
}

/// [`super::Rebuild`] for the formats this module has.
pub(super) struct Blocks<'t>(Kind<'t>);

enum Kind<'t> {
    Plain(u8, &'t Constants, Past<PastPlain>),
    Seven(&'t [Control], Past<Past7>),
}

/// Two 4-bit symbols, the first on the even bits.
const SPREAD: [u8; 16] = {
    let mut t = [0; 16];
    let mut v = 0;
    while v < 16 {
        t[v] = (v & 1 | (v & 2) << 1 | (v & 4) << 2 | (v & 8) << 3) as u8;
        v += 1;
    }
    t
};

/// [`super::references`]: how far back the endpoints' and the indices' are.
#[inline(always)]
fn references(s: &[u8], paired: bool) -> (u8, u8) {
    let two = |a: u8, b: u8| SPREAD[usize::from(a & 15)] | SPREAD[usize::from(b & 15)] << 1;
    let (d, ix) = if paired {
        (two(s[0], s[1]), two(s[2], s[3]))
    } else {
        (s[0], s[1])
    };
    let delta = (d >> 1) ^ (d & 1).wrapping_neg();
    (ix.wrapping_add(delta), ix)
}

impl<'t> Blocks<'t> {
    /// Whether this module rebuilds format `bc` here: it needs SSE4.1.
    pub(super) fn has(bc: u8, t: &Tables) -> bool {
        is_x86_feature_detected!("sse4.1")
            && match bc {
                1 | 3 | 4 | 5 => true,
                7 => t.blocks.seven.is_some(),
                _ => false,
            }
    }

    /// None where [`Blocks::has`] says no.
    pub(super) fn new(bc: u8, t: &'t Tables) -> Option<Blocks<'t>> {
        if !Blocks::has(bc, t) {
            return None;
        }
        let t = &t.blocks;
        match bc {
            1 | 3 | 4 | 5 => Some(Kind::Plain(bc, t, Past::new(&t.plain[usize::from(bc)]))),
            7 => {
                let (controls, dictionary) = t.seven.as_ref()?;
                Some(Kind::Seven(controls, Past::new(dictionary)))
            }
            _ => None,
        }
        .map(Blocks)
    }

    /// The next blocks from `records` into `out`.
    pub(super) fn run(&mut self, records: &[u8], out: &mut [u8]) -> Result<(), Error> {
        // SAFETY: [`Blocks::new`] found SSE4.1.
        unsafe {
            match &mut self.0 {
                Kind::Plain(1, t, past) => plain::<1, 12, 8>(t, past, records, out),
                Kind::Plain(3, t, past) => plain::<3, 24, 16>(t, past, records, out),
                Kind::Plain(4, t, past) => plain::<4, 12, 8>(t, past, records, out),
                Kind::Plain(_, t, past) => plain::<5, 24, 16>(t, past, records, out),
                Kind::Seven(controls, past) => return seven(controls, past, records, out),
            }
        }
        Ok(())
    }
}

// The formats of [`super::Plain`].

/// The top bit of every 3-bit and every 2-bit index.
const TOP3: u64 = 0o4444_4444_4444_4444;
const TOP2: u64 = 0xaaaa_aaaa;

/// Index by index sums, each modulo its width.
#[inline(always)]
fn add(a: u64, b: u64, top: u64) -> u64 {
    ((a & !top) + (b & !top)) ^ ((a ^ b) & top)
}

#[inline(always)]
fn quads(rank: &[u16; 256], s: &[u8]) -> u64 {
    let r = |k: usize| u64::from(rank[usize::from(s[k])]);
    r(0) | r(1) << 4 | r(2) << 16 | r(3) << 20
}

#[inline(always)]
fn pairs(rank: &[u8; 64], s: &[u8]) -> u64 {
    let r = |k: usize| u64::from(rank[usize::from(s[k] & 63)]) << (6 * k);
    r(0) | r(1) | r(2) | r(3) | r(4) | r(5) | r(6) | r(7)
}

/// Two 5:6:5 colours and the codes of 2-bit indices along their line
/// (0, 2, 3, 1).
#[inline(always)]
fn colors(ep: u64, ix: u64) -> u64 {
    let color = |e: u64| (e & 31) << 11 | (e >> 8 & 63) << 5 | e >> 16 & 31;
    let codes = (ix ^ ix << 1) & TOP2 | ix >> 1 & (TOP2 >> 1);
    color(ep) | color(ep >> 24) << 16 | codes << 32
}

/// Two 8-bit values 128 above the endpoints and the codes of 3-bit indices
/// along their line (0, 2, 3, 4, 5, 6, 7, 1).
#[inline(always)]
fn alphas(ep: u64, ix: u64) -> u64 {
    // Index + 1 but for the ends, whose bits are all alike.
    let mixed = (ix ^ ix >> 1 | ix >> 1 ^ ix >> 2) & (TOP3 >> 2);
    let codes = add(ix, TOP3 >> 2, TOP3) ^ (TOP3 >> 2 ^ mixed);
    (ep & 0xffff ^ 0x8080) | codes << 16
}

#[target_feature(enable = "sse4.1")]
fn plain<const BC: u8, const RECORD: usize, const BLOCK: usize>(
    t: &Constants,
    past: &mut Past<PastPlain>,
    records: &[u8],
    out: &mut [u8],
) {
    let widths: [u8; 8] = match BC {
        1 => super::BC1.ep,
        3 => super::BC3.ep,
        4 => super::BC4.ep,
        _ => super::BC5.ep,
    };
    let keep = u64::from_le_bytes(widths.map(|bits| ((1u16 << bits) - 1) as u8));
    let ones = u64::from_le_bytes([1; 8]);
    let (records, _) = records.as_chunks::<RECORD>();
    let (out, _) = out.as_chunks_mut::<BLOCK>();
    for (s, out) in records.iter().zip(out) {
        let (ep_ref, ix_ref) = references(s, BC == 3 || BC == 5);
        let at = past.next();
        let ep_ref = past.get(at, ep_ref).ep;
        let ix_ref = past.get(at, ix_ref).ix;
        let e: [u8; 8] = match BC {
            1 => [s[2], s[3], s[4], s[5], s[6], s[7], 0, 0],
            // Colour lanes carry each channel's two endpoints together.
            3 => [s[14], s[16], s[18], s[15], s[17], s[19], s[4], s[5]],
            4 => [s[2], s[3], 0, 0, 0, 0, 0, 0],
            _ => [s[4], s[5], s[6], s[7], 0, 0, 0, 0],
        };
        // Zigzag, then the sums of the bytes, all modulo the widths.
        let e = u64::from_le_bytes(e);
        let e = ((e >> 1) & (0x7f * ones)) ^ ((e & ones) * 0xff);
        let (a, b, top) = (e & keep, ep_ref & keep, 0x80 * ones);
        let ep = (((a & !top) + (b & !top)) ^ ((a ^ b) & top)) & keep;
        let residual = match BC {
            1 => [0, quads(&t.rank1, &s[8..12])],
            3 => [pairs(&t.rank3a, &s[6..14]), quads(&t.rank3c, &s[20..24])],
            4 => [pairs(&t.rank4, &s[4..12]), 0],
            _ => [pairs(&t.rank5, &s[8..16]), pairs(&t.rank5, &s[16..24])],
        };
        let ix = [
            add(residual[0], ix_ref[0], TOP3),
            add(residual[1], ix_ref[1], if BC == 5 { TOP3 } else { TOP2 }),
        ];
        past.blocks[at] = PastPlain { ep, ix };
        let (first, second) = match BC {
            1 => (colors(ep, ix[1]), 0),
            3 => (alphas(ep >> 48, ix[0]), colors(ep, ix[1])),
            4 => (alphas(ep, ix[0]), 0),
            _ => (alphas(ep, ix[0]), alphas(ep >> 16, ix[1])),
        };
        out[..8].copy_from_slice(&first.to_le_bytes());
        if BLOCK == 16 {
            out[8..].copy_from_slice(&second.to_le_bytes());
        }
    }
}

// BC7.

#[inline]
#[target_feature(enable = "sse4.1")]
fn load<T: Copy, const N: usize>(from: &[T; N]) -> __m128i {
    const { assert!(size_of::<[T; N]>() == 16) };
    // SAFETY: an unaligned load of the array's 16 bytes, of plain integers.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn load8(from: &[u8; 8]) -> __m128i {
    _mm_cvtsi64_si128(i64::from_le_bytes(*from))
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn store(to: &mut [u8; 16], v: __m128i) {
    // SAFETY: an unaligned store of 16 bytes into a 16-byte array.
    unsafe { _mm_storeu_si128(to.as_mut_ptr().cast(), v) }
}

/// Bytes `from..from + N` of a record.
#[inline(always)]
fn part<const N: usize>(s: &[u8; 32], from: usize) -> &[u8; N] {
    s[from..].first_chunk().unwrap_or(&[0; N])
}

/// Zigzag residuals (0, -1, 1, -2, ...).
#[inline]
#[target_feature(enable = "sse4.1")]
fn zigzag(v: __m128i) -> __m128i {
    let half = _mm_and_si128(_mm_srli_epi16::<1>(v), _mm_set1_epi8(0x7f));
    let odd = _mm_and_si128(v, _mm_set1_epi8(1));
    _mm_xor_si128(half, _mm_sub_epi8(_mm_setzero_si128(), odd))
}

/// Index residuals from eight bytes that carry two each, on their even and
/// their odd bits (`from` gives each pixel its byte): zigzag-coded 4-bit
/// numbers, here in the top halves of the pixels' bytes.
#[inline]
#[target_feature(enable = "sse4.1")]
fn residuals(s: __m128i, from: &[u8; 16]) -> __m128i {
    // The odd bits come first in all but the last row.
    const EVEN: [u8; 16] = [
        0, 0x55, 0, 0x55, 0, 0x55, 0, 0x55, 0, 0x55, 0, 0x55, 0x55, 0, 0x55, 0,
    ];
    const ODD: [u8; 16] = [
        0x55, 0, 0x55, 0, 0x55, 0, 0x55, 0, 0x55, 0, 0x55, 0, 0, 0x55, 0, 0x55,
    ];
    // Bit 0 (the sign) turns the other three over; they are bits 2, 4 and 6
    // before, 4, 5 and 6 after.
    const LOW: [u8; 16] = [0, 0xf0, 0, 0, 0x10, 0xe0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    const HIGH: [u8; 16] = [0, 0x20, 0, 0, 0x40, 0x60, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let both = _mm_shuffle_epi8(s, load(from));
    let bits = _mm_or_si128(
        _mm_and_si128(both, load(&EVEN)),
        _mm_and_si128(_mm_srli_epi16::<1>(both), load(&ODD)),
    );
    let nibble = _mm_set1_epi8(15);
    _mm_xor_si128(
        _mm_shuffle_epi8(load(&LOW), _mm_and_si128(bits, nibble)),
        _mm_shuffle_epi8(
            load(&HIGH),
            _mm_and_si128(_mm_srli_epi16::<4>(bits), nibble),
        ),
    )
}

#[target_feature(enable = "sse4.1")]
fn seven(
    controls: &[Control],
    past: &mut Past<Past7>,
    records: &[u8],
    out: &mut [u8],
) -> Result<(), Error> {
    const NONE: u8 = 0x80;
    /// Row 2's bytes from the record's byte 10 on.
    const ROW2: [u8; 16] = [
        10, 11, 0, 1, 8, 9, NONE, NONE, NONE, NONE, NONE, NONE, NONE, NONE, NONE, NONE,
    ];
    /// Rows 0 and 1 of a reference: row 0 twice where it has one subset.
    const ROWS: [[u8; 16]; 2] = [
        [0, 1, 2, 3, 4, 5, 6, 7, 0, 1, 2, 3, 4, 5, 6, 7],
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    ];
    /// Each pixel's byte: from the record's byte 16 on, and from byte 8 on.
    const FIRST: [u8; 16] = [6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
    const SECOND: [u8; 16] = [4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 12, 12, 13, 13];
    let (records, _) = records.as_chunks::<32>();
    let (out, _) = out.as_chunks_mut::<16>();
    for (s, out) in records.iter().zip(out) {
        let (ep_ref, ix_ref) = references(s, true);
        let c = &controls[usize::from(s[31] & 15) << 5 | usize::from(s[30] & 31)];
        if c.mode == 8 {
            return Err(Error("unused BC7 control code"));
        }
        let at = past.next();
        // Endpoints. Rows the reference lacks build on its first row.
        let r = past.get(at, ep_ref);
        let shift = load(&c.shift);
        let sum = |stored: __m128i, base: __m128i, keep: &[u8; 16]| {
            let (residual, keep) = (_mm_mullo_epi16(zigzag(stored), shift), load(keep));
            _mm_add_epi8(_mm_and_si128(residual, keep), _mm_and_si128(base, keep))
        };
        let base = _mm_shuffle_epi8(
            load(r.ep.first_chunk::<16>().unwrap_or(&[0; 16])),
            load(&ROWS[usize::from(r.subsets >= 2)]),
        );
        let rows01 = sum(load(part::<16>(s, 4)), base, &c.keep[0]);
        let third = if r.subsets == 3 { 16 } else { 0 };
        let base = load8(r.ep[third..].first_chunk().unwrap_or(&[0; 8]));
        let row2 = _mm_shuffle_epi8(load(part::<16>(s, 10)), load(&ROW2));
        let row2 = sum(row2, base, &c.keep[1]);
        // Indices.
        let r = past.get(at, ix_ref);
        let index = |set: usize, residual: __m128i| {
            let keep = load(&c.ix_keep[set]);
            let residual = _mm_and_si128(_mm_mullo_epi16(residual, load(&c.ix_shift[set])), keep);
            _mm_and_si128(_mm_add_epi8(residual, load(&r.ix[set])), keep)
        };
        let ix0 = index(0, residuals(load(part::<16>(s, 16)), &FIRST));
        let ix1 = index(1, residuals(load(part::<16>(s, 8)), &SECOND));
        let b = &mut past.blocks[at];
        if let Some(rows) = b.ep.first_chunk_mut() {
            store(rows, rows01);
        }
        b.ep[16..].copy_from_slice(&_mm_cvtsi128_si64(row2).to_le_bytes());
        b.subsets = c.subsets.into();
        store(&mut b.ix[0], ix0);
        store(&mut b.ix[1], ix1);
        *out = match c.mode {
            0 => pack::<0>(c, rows01, row2, ix0, ix1),
            1 => pack::<1>(c, rows01, row2, ix0, ix1),
            2 => pack::<2>(c, rows01, row2, ix0, ix1),
            3 => pack::<3>(c, rows01, row2, ix0, ix1),
            4 => pack::<4>(c, rows01, row2, ix0, ix1),
            5 => pack::<5>(c, rows01, row2, ix0, ix1),
            6 => pack::<6>(c, rows01, row2, ix0, ix1),
            _ => pack::<7>(c, rows01, row2, ix0, ix1),
        }
        .to_le_bytes();
    }
    Ok(())
}

/// `v` without its bit `at`.
#[inline(always)]
fn without(v: u64, at: u8) -> u64 {
    let below = (1u64 << at) - 1;
    v & below | v >> 1 & !below
}

/// Sixteen indices of `BITS` bits side by side.
#[inline]
#[target_feature(enable = "sse4.1")]
fn together<const BITS: i32>(ix: __m128i) -> u64 {
    let low = |v: __m128i| _mm_cvtsi128_si64(v) as u64;
    match BITS {
        2 => {
            let ix = _mm_and_si128(_mm_srli_epi16::<6>(ix), _mm_set1_epi8(3));
            let ix = _mm_maddubs_epi16(ix, _mm_set1_epi16(0x0401));
            let ix = _mm_madd_epi16(ix, _mm_set1_epi32(0x0010_0001));
            let ix = _mm_shuffle_epi8(ix, _mm_set1_epi32(0x0c08_0400));
            low(ix) & 0xffff_ffff
        }
        3 => {
            let ix = _mm_and_si128(_mm_srli_epi16::<5>(ix), _mm_set1_epi8(7));
            let ix = _mm_maddubs_epi16(ix, _mm_set1_epi16(0x0801));
            let ix = _mm_madd_epi16(ix, _mm_set1_epi32(0x0040_0001));
            let ix = low(_mm_packus_epi32(ix, ix));
            let ix = ix & 0x0fff_0000_0fff | (ix & 0x0fff_0000_0fff_0000) >> 4;
            ix & 0xff_ffff | (ix >> 32) << 24
        }
        _ => {
            let ix = _mm_or_si128(
                _mm_and_si128(_mm_srli_epi16::<4>(ix), _mm_set1_epi16(0x0f)),
                _mm_and_si128(_mm_srli_epi16::<8>(ix), _mm_set1_epi16(0xf0)),
            );
            low(_mm_packus_epi16(ix, ix))
        }
    }
}

/// [`super::bc7_pack`] for one mode.
#[inline]
#[target_feature(enable = "sse4.1")]
fn pack<const MODE: usize>(
    c: &Control,
    rows01: __m128i,
    row2: __m128i,
    ix0: __m128i,
    ix1: __m128i,
) -> u128 {
    // Colour bits without the p-bit, which is red's next lower bit.
    let bits: i32 = [4, 6, 5, 7, 5, 7, 7, 5][MODE];
    let mode = 1u128 << MODE;
    let low = |v: __m128i| _mm_cvtsi128_si64(v) as u64;
    let high = |v: __m128i| _mm_extract_epi64::<1>(v) as u64;
    // Four bits a byte apart, side by side.
    let gather = |v: u64| {
        let v = v & 0x0101_0101;
        let v = v | v >> 7;
        (v | v >> 14) & 15
    };
    if MODE == 6 {
        let rows = low(rows01);
        let v = rows >> 1 & 0x7f7f_7f7f_7f7f_7f7f;
        let v = v & 0x007f_007f_007f_007f | v >> 1 & 0x3f80_3f80_3f80_3f80;
        let v = v & 0x0000_3fff_0000_3fff | v >> 2 & 0x0fff_c000_0fff_c000;
        let v = v & 0x0fff_ffff | v >> 4 & 0x00ff_ffff_f000_0000;
        let ix = without(together::<4>(ix0), 3);
        let first = 1 << 6 | v << 7 | rows << 63;
        return u128::from(first) | u128::from(rows >> 8 & 1 | ix << 1) << 64;
    }
    if MODE == 4 || MODE == 5 {
        // Rotation: the channel in alpha's place.
        let mut ep = [0u16; 8];
        // SAFETY: an unaligned store of 16 bytes into a 16-byte array.
        unsafe { _mm_storeu_si128(ep.as_mut_ptr().cast(), rows01) };
        ep.swap(3, usize::from(c.rotation.wrapping_sub(1) & 3));
        let bits = bits as u32;
        let two = |v: u16, bits: u32| {
            u64::from((v & 0xff) >> (8 - bits)) | u64::from(v >> 8 >> (8 - bits)) << bits
        };
        let colors =
            two(ep[0], bits) | two(ep[1], bits) << (2 * bits) | two(ep[2], bits) << (4 * bits);
        let alphas = two(ep[3], bits + 1);
        let ends = u128::from(colors) | u128::from(alphas) << (6 * bits);
        let rotation = u128::from(c.rotation);
        return if MODE == 4 {
            let (ix0, ix1) = (
                without(together::<3>(ix0), 2),
                without(together::<2>(ix1), 1),
            );
            mode | rotation << 5
                | u128::from(c.selection) << 7
                | ends << 8
                | u128::from(ix1) << 50
                | u128::from(ix0) << 81
        } else {
            let (ix0, ix1) = (
                without(together::<2>(ix0), 1),
                without(together::<2>(ix1), 1),
            );
            mode | rotation << 6 | ends << 8 | u128::from(ix0) << 66 | u128::from(ix1) << 97
        };
    }
    // Two or three subsets: a channel's endpoints together.
    let ends = _mm_unpacklo_epi16(rows01, _mm_unpackhi_epi64(rows01, rows01));
    let red = low(ends);
    let down = _mm_cvtsi32_si128(8 - bits);
    let value = _mm_set1_epi8((0xff >> (8 - bits)) as i8);
    // Weights 1 and 2^bits, the unsigned side of the products.
    let side = _mm_set1_epi16(1 | 1 << (8 + bits));
    let ends = _mm_and_si128(_mm_srl_epi16(ends, down), value);
    let ends = _mm_madd_epi16(
        _mm_maddubs_epi16(side, ends),
        _mm_set1_epi32(1 | 1 << (16 + 2 * bits)),
    );
    let mut each = 4 * bits as u32;
    let mut channels = ends;
    if MODE == 0 || MODE == 2 {
        let more = _mm_and_si128(_mm_srl_epi16(row2, down), value);
        let more = _mm_cvtepu16_epi32(_mm_maddubs_epi16(side, more));
        channels = _mm_or_si128(ends, _mm_sll_epi32(more, _mm_cvtsi32_si128(4 * bits)));
        each += 2 * bits as u32;
    }
    let (rg, ba) = (low(channels), high(channels));
    let rg = rg & 0xffff_ffff | (rg >> 32) << each;
    let mut ends = u128::from(rg) | u128::from(ba & 0xffff_ffff) << (2 * each);
    let mut after = 3 * each;
    if MODE == 7 {
        ends |= u128::from(ba >> 32) << after;
        after += each;
    }
    let part = u128::from(c.part);
    let (start, head) = if MODE == 0 {
        (5, mode | (part & 15) << 1)
    } else {
        (MODE as u32 + 7, mode | part << (MODE + 1))
    };
    after += start;
    // The p-bits: red's next bit, of every endpoint or of every subset.
    let p = red >> (7 - bits);
    let (p, count) = match MODE {
        0 => {
            let third = low(row2) >> (7 - bits);
            (gather(p) | (third & 1) << 4 | (third >> 8 & 1) << 5, 6)
        }
        1 => (p & 1 | (p >> 16 & 1) << 1, 2),
        2 => (0, 0),
        _ => (gather(p), 4),
    };
    let ix = if MODE <= 1 {
        without(together::<3>(ix0), 2)
    } else {
        without(together::<2>(ix0), 1)
    };
    let mut ix = without(ix, c.drop[0]);
    if MODE == 0 || MODE == 2 {
        ix = without(ix, c.drop[1]);
    }
    head | ends << start | u128::from(p) << after | u128::from(ix) << (after + count)
}
