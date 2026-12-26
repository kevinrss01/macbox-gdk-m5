//! zlib streams (RFC 1950 and 1951) decoded in one go, from a whole source
//! into a destination of known size.
//!
//! A general decoder stops and resumes anywhere, which costs it checks at
//! every symbol. Here the source and the destination are complete, so the
//! common case ([`Inflater::fast`]) needs none while both have a few hundred
//! bytes left: it reads 8 bytes at a time, looks a symbol up in one table and
//! copies matches in whole words. The last bytes go through the same steps
//! with checks. The stream's checksum is verified as every zlib decoder does.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Error(pub &'static str);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "zlib: {}", self.0)
    }
}

impl std::error::Error for Error {}

const TRUNCATED: Error = Error("the stream ends early");
const FULL: Error = Error("more data than the destination holds");
const BAD_CODE: Error = Error("a code that stands for nothing");
const BAD_DISTANCE: Error = Error("a match before the first byte");

/// The longest code, in bits.
const LONGEST: usize = 15;
/// Bits a table is looked up with; longer codes go on in a second table.
const LITERAL_BITS: usize = 11;
const DISTANCE_BITS: usize = 8;
/// The entries of the first table and of every second one, at worst (zlib's
/// `enough 288 11 15` and `enough 32 8 15`).
const LITERALS: usize = 2342;
const DISTANCES: usize = 402;

// A table entry. Bits 0-7: the bits to take, extra bits included. Bits 8-12:
// those of the code alone. Bits 16-30: the literal, or the length or distance
// before its extra bits.
/// The value is a literal byte.
const LITERAL: u32 = 1 << 31;
/// Neither a literal nor a length or distance.
const OTHER: u32 = 1 << 15;
/// With [`OTHER`]: the code goes on in the table at the value, which has as
/// many bits as bits 8-12 say; bits 0-7 are the first table's.
const LONGER: u32 = 1 << 14;
/// With [`OTHER`]: the end of the block.
const END: u32 = 1 << 13;
/// With [`OTHER`] alone: no symbol has this code.
const NOTHING: u32 = OTHER;

const LENGTHS: [(u16, u8); 29] = [
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 0),
    (11, 1),
    (13, 1),
    (15, 1),
    (17, 1),
    (19, 2),
    (23, 2),
    (27, 2),
    (31, 2),
    (35, 3),
    (43, 3),
    (51, 3),
    (59, 3),
    (67, 4),
    (83, 4),
    (99, 4),
    (115, 4),
    (131, 5),
    (163, 5),
    (195, 5),
    (227, 5),
    (258, 0),
];
const DISTANCES_FROM: [(u16, u8); 30] = [
    (1, 0),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 1),
    (7, 1),
    (9, 2),
    (13, 2),
    (17, 3),
    (25, 3),
    (33, 4),
    (49, 4),
    (65, 5),
    (97, 5),
    (129, 6),
    (193, 6),
    (257, 7),
    (385, 7),
    (513, 8),
    (769, 8),
    (1025, 9),
    (1537, 9),
    (2049, 10),
    (3073, 10),
    (4097, 11),
    (6145, 11),
    (8193, 12),
    (12289, 12),
    (16385, 13),
    (24577, 13),
];
/// The order in which a block gives the lengths of the codes for lengths.
const ORDER: [u8; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// What symbol `s` of the literal and length alphabet stands for, without
/// the length of its code.
const fn literal_entry(s: usize) -> u32 {
    if s < 256 {
        LITERAL | (s as u32) << 16
    } else if s == 256 {
        OTHER | END
    } else if s < 286 {
        let (base, extra) = LENGTHS[s - 257];
        (base as u32) << 16 | extra as u32
    } else {
        NOTHING
    }
}

const fn distance_entry(s: usize) -> u32 {
    if s < 30 {
        let (base, extra) = DISTANCES_FROM[s];
        (base as u32) << 16 | extra as u32
    } else {
        NOTHING
    }
}

const LITERAL_ENTRIES: [u32; 288] = {
    let mut t = [0; 288];
    let mut s = 0;
    while s < t.len() {
        t[s] = literal_entry(s);
        s += 1;
    }
    t
};
const DISTANCE_ENTRIES: [u32; 32] = {
    let mut t = [0; 32];
    let mut s = 0;
    while s < t.len() {
        t[s] = distance_entry(s);
        s += 1;
    }
    t
};

/// Fills `table` (looked up with `bits` bits first) for the canonical code
/// whose symbols have codes of `lengths` bits, 0 for none.
fn build(
    lengths: &[u8],
    entries: &[u32],
    bits: usize,
    may_lack: bool,
    table: &mut [u32],
) -> Result<(), Error> {
    let mut counts = [0u16; LONGEST + 1];
    for &n in lengths {
        counts[usize::from(n)] += 1;
    }
    counts[0] = 0;
    let longest = counts.iter().rposition(|&n| n != 0).unwrap_or(0);
    // The code space left over after each length.
    let mut left = 1i32;
    for &n in &counts[1..] {
        left = 2 * left - i32::from(n);
        if left < 0 {
            return Err(Error("more codes than their lengths have room for"));
        }
    }
    // As zlib: a code with holes is one symbol of one bit, or none at all.
    if left > 0 && !(may_lack && longest <= 1) {
        return Err(Error("codes that leave a gap"));
    }
    let mut first = [0u16; LONGEST + 2];
    for n in 1..=LONGEST {
        first[n + 1] = first[n] + counts[n];
    }
    let mut sorted = [0u16; 288];
    let mut at = first;
    for (s, &n) in lengths.iter().enumerate() {
        if n != 0 {
            sorted[usize::from(at[usize::from(n)])] = s as u16;
            at[usize::from(n)] += 1;
        }
    }
    // Codes count up within and across lengths, highest bit first; the stream
    // has them lowest bit first, so a table index is a code reversed. Each
    // length's table is the last one's, twice.
    let size = 1usize << bits;
    table[..size].fill(NOTHING | 1);
    let mut code = 0u32;
    let entry = |s: u16, take: usize| {
        let e = entries[usize::from(s)];
        e + ((take as u32) << 8 | take as u32)
    };
    for n in 1..=bits {
        table.copy_within(0..1 << (n - 1), 1 << (n - 1));
        for &s in &sorted[usize::from(first[n])..usize::from(first[n + 1])] {
            let index = (code << (32 - n)).reverse_bits() as usize;
            table[index] = entry(s, n);
            code += 1;
        }
        code <<= 1;
    }
    let mut free = size;
    let mut n = bits + 1;
    // Codes of one prefix come one after the other: a second table each.
    let (mut prefix, mut second, mut second_bits) = (usize::MAX, 0, 0);
    while n <= longest {
        for (k, &s) in sorted[usize::from(first[n])..usize::from(first[n + 1])]
            .iter()
            .enumerate()
        {
            let index = (code << (32 - n)).reverse_bits() as usize;
            if index & (size - 1) != prefix {
                prefix = index & (size - 1);
                second = free;
                // As many bits as the codes from here on need to fill it.
                second_bits = n - bits;
                let mut room = (1i32 << second_bits) - (i32::from(counts[n]) - k as i32);
                while room > 0 && bits + second_bits < longest {
                    second_bits += 1;
                    room = 2 * room - i32::from(counts[bits + second_bits]);
                }
                free += 1 << second_bits;
                let t = table
                    .get_mut(second..free)
                    .ok_or(Error("codes that leave a gap"))?;
                t.fill(NOTHING | 1);
                table[prefix] = OTHER
                    | LONGER
                    | (second as u32) << 16
                    | (second_bits as u32) << 8
                    | bits as u32;
            }
            for i in (index >> bits..1 << second_bits).step_by(1 << (n - bits)) {
                table[second + i] = entry(s, n - bits);
            }
            code += 1;
        }
        code <<= 1;
        n += 1;
    }
    Ok(())
}

/// The bits not yet taken, lowest first.
#[derive(Clone, Copy)]
struct Bits<'a> {
    src: &'a [u8],
    /// The next byte of `src` to load.
    at: usize,
    held: u64,
    count: u32,
    /// Zero bytes loaded past the end of `src`.
    missing: u32,
}

impl Bits<'_> {
    /// Loads bytes until at least 56 bits are held, zeros past the end.
    #[inline]
    fn refill(&mut self) {
        while self.count < 56 {
            match self.src.get(self.at) {
                Some(&b) => {
                    self.held |= u64::from(b) << self.count;
                    self.at += 1;
                }
                None => self.missing += 1,
            }
            self.count += 8;
        }
    }

    #[inline]
    fn take(&mut self, n: u32) -> u32 {
        let v = (self.held & ((1 << n) - 1)) as u32;
        self.held >>= n;
        self.count -= n;
        v
    }

    /// Bits taken that the source does not have.
    fn overrun(&self) -> bool {
        self.count < 8 * self.missing
    }

    /// Goes back to the byte after the last bit taken.
    fn align(&mut self) -> Result<(), Error> {
        if self.overrun() {
            return Err(TRUNCATED);
        }
        self.at -= (self.count / 8 - self.missing) as usize;
        (self.held, self.count, self.missing) = (0, 0, 0);
        Ok(())
    }
}

/// A decoder's tables, to keep from one stream to the next.
pub struct Inflater {
    literals: [u32; LITERALS],
    distances: [u32; DISTANCES],
    /// Whether the tables are those of the format's fixed codes.
    fixed: bool,
}

impl Default for Inflater {
    fn default() -> Inflater {
        Inflater {
            literals: [NOTHING | 1; LITERALS],
            distances: [NOTHING | 1; DISTANCES],
            fixed: false,
        }
    }
}

impl Inflater {
    /// Decodes the zlib stream at the start of `src` into `out` and returns the
    /// bytes written, which may be fewer than `out` holds. Bytes after the
    /// stream are ignored.
    pub fn decode(&mut self, src: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        let &[method, flags, ref rest @ ..] = src else {
            return Err(TRUNCATED);
        };
        if u16::from_be_bytes([method, flags]) % 31 != 0 || method & 15 != 8 || method >> 4 > 7 {
            return Err(Error("not a zlib header"));
        }
        if flags & 0x20 != 0 {
            return Err(Error("a preset dictionary"));
        }
        let mut bits = Bits {
            src: rest,
            at: 0,
            held: 0,
            count: 0,
            missing: 0,
        };
        let mut to = 0;
        loop {
            bits.refill();
            let last = bits.take(1) != 0;
            match bits.take(2) {
                0 => {
                    bits.align()?;
                    let rest = &bits.src[bits.at..];
                    let &[a, b, c, d, ref data @ ..] = rest else {
                        return Err(TRUNCATED);
                    };
                    let size = u16::from_le_bytes([a, b]);
                    if size != !u16::from_le_bytes([c, d]) {
                        return Err(Error("a stored block's length does not match its check"));
                    }
                    let size = usize::from(size);
                    let data = data.get(..size).ok_or(TRUNCATED)?;
                    out.get_mut(to..to + size)
                        .ok_or(FULL)?
                        .copy_from_slice(data);
                    bits.at += 4 + size;
                    to += size;
                }
                kind @ (1 | 2) => {
                    if kind == 1 {
                        self.fixed_codes()?;
                    } else {
                        self.fixed = false;
                        self.codes(&mut bits)?;
                    }
                    to = self.fast(&mut bits, out, to)?;
                }
                _ => return Err(Error("a block of no kind")),
            }
            if last {
                break;
            }
        }
        bits.align()?;
        let sum = bits.src[bits.at..].first_chunk().ok_or(TRUNCATED)?;
        if u32::from_be_bytes(*sum) != adler32(&out[..to]) {
            return Err(Error("the checksum does not match"));
        }
        Ok(to)
    }

    fn fixed_codes(&mut self) -> Result<(), Error> {
        if !self.fixed {
            let lengths: [u8; 288] = std::array::from_fn(|s| match s {
                0..144 => 8,
                144..256 => 9,
                256..280 => 7,
                _ => 8,
            });
            build(
                &lengths,
                &LITERAL_ENTRIES,
                LITERAL_BITS,
                false,
                &mut self.literals,
            )?;
            build(
                &[5; 32],
                &DISTANCE_ENTRIES,
                DISTANCE_BITS,
                false,
                &mut self.distances,
            )?;
            self.fixed = true;
        }
        Ok(())
    }

    /// Reads the codes at the start of a block.
    fn codes(&mut self, bits: &mut Bits<'_>) -> Result<(), Error> {
        let literals = bits.take(5) as usize + 257;
        let distances = bits.take(5) as usize + 1;
        let codes = bits.take(4) as usize + 4;
        if literals > 286 || distances > 30 {
            return Err(Error("more symbols than there are"));
        }
        let mut own = [0u8; 19];
        for &s in &ORDER[..codes] {
            if bits.count < 3 {
                bits.refill();
            }
            own[usize::from(s)] = bits.take(3) as u8;
        }
        const OWN: [u32; 19] = {
            let mut t = [0; 19];
            let mut s = 0;
            while s < t.len() {
                t[s] = (s as u32) << 16;
                s += 1;
            }
            t
        };
        let mut table = [0u32; 128];
        build(&own, &OWN, 7, false, &mut table)?;
        let mut lengths = [0u8; 286 + 30];
        let total = literals + distances;
        let mut n = 0;
        while n < total {
            if bits.count < 14 {
                bits.refill();
            }
            let entry = table[(bits.held & 127) as usize];
            if entry & OTHER != 0 {
                return Err(BAD_CODE);
            }
            bits.take(entry & 0xff);
            let (value, times) = match entry >> 16 {
                16 => {
                    let last = n.checked_sub(1).ok_or(Error("a repeat of nothing"))?;
                    (lengths[last], 3 + bits.take(2) as usize)
                }
                17 => (0, 3 + bits.take(3) as usize),
                18 => (0, 11 + bits.take(7) as usize),
                length => (length as u8, 1),
            };
            lengths[..total]
                .get_mut(n..n + times)
                .ok_or(Error("a repeat past the last symbol"))?
                .fill(value);
            n += times;
        }
        if bits.overrun() {
            return Err(TRUNCATED);
        }
        if lengths[256] == 0 {
            return Err(Error("a block without an end"));
        }
        let (literals, distances) = lengths[..total].split_at(literals);
        build(
            literals,
            &LITERAL_ENTRIES,
            LITERAL_BITS,
            true,
            &mut self.literals,
        )?;
        build(
            distances,
            &DISTANCE_ENTRIES,
            DISTANCE_BITS,
            true,
            &mut self.distances,
        )
    }

    /// Decodes a block's symbols into `out` from `to` on, and returns where it
    /// ends.
    fn fast(&self, bits: &mut Bits<'_>, out: &mut [u8], mut to: usize) -> Result<usize, Error> {
        /// One iteration reads up to two words and writes up to three
        /// literals or two literals followed by one match.
        const IN: usize = 16;
        const OUT: usize = 2 + 258;
        const LITERAL_MASK: u64 = (1 << LITERAL_BITS) - 1;
        const DISTANCE_MASK: u64 = (1 << DISTANCE_BITS) - 1;
        let src = bits.src;
        if bits.missing == 0 && src.len() >= IN && out.len() >= OUT {
            let (last_at, last_to) = (src.len() - IN, out.len() - OUT);
            let (from, dst) = (src.as_ptr(), out.as_mut_ptr());
            let (mut at, mut held, mut count) = (bits.at, bits.held, bits.count);
            /// Loads whole bytes until 56 to 63 bits are held.
            macro_rules! refill {
                () => {
                    // SAFETY: `at` is at most `last_at` at the start of an
                    // iteration, whose refills (two) move it by 7 bytes each at
                    // most: 8 bytes from there are inside `src`.
                    let more = unsafe { from.add(at).cast::<u64>().read_unaligned() };
                    held |= u64::from_le(more) << count;
                    at += ((63 - count) >> 3) as usize;
                    count |= 56;
                };
            }
            let mut end = Ok(false);
            while at <= last_at && to <= last_to {
                refill!();
                // SAFETY: the mask is below the table's length.
                let look = |held: u64| unsafe {
                    *self.literals.get_unchecked((held & LITERAL_MASK) as usize)
                };
                let mut entry = look(held);
                // Two literals and a third, or a match, are at most 11 + 11
                // bits and 20 more.
                let mut before = held;
                held >>= entry & 63;
                count -= entry & 0xff;
                if entry & LITERAL != 0 {
                    // SAFETY: `to` is at most `last_to`, here and below plus the
                    // literals written: inside `out`.
                    unsafe { dst.add(to).write((entry >> 16) as u8) };
                    to += 1;
                    entry = look(held);
                    before = held;
                    held >>= entry & 63;
                    count -= entry & 0xff;
                    if entry & LITERAL != 0 {
                        // SAFETY: as above.
                        unsafe { dst.add(to).write((entry >> 16) as u8) };
                        to += 1;
                        entry = look(held);
                        before = held;
                        held >>= entry & 63;
                        count -= entry & 0xff;
                        if entry & LITERAL != 0 {
                            // SAFETY: as above.
                            unsafe { dst.add(to).write((entry >> 16) as u8) };
                            to += 1;
                            continue;
                        }
                    }
                }
                if entry & OTHER != 0 {
                    if entry & LONGER != 0 {
                        let index = held & ((1 << (entry >> 8 & 31)) - 1);
                        entry = self.literals[(entry >> 16 & 0x3fff) as usize + index as usize];
                        before = held;
                        held >>= entry & 63;
                        count -= entry & 0xff;
                        if entry & LITERAL != 0 {
                            // SAFETY: as above.
                            unsafe { dst.add(to).write((entry >> 16) as u8) };
                            to += 1;
                            continue;
                        }
                    }
                    if entry & OTHER != 0 {
                        end = if entry & END != 0 {
                            Ok(true)
                        } else {
                            Err(BAD_CODE)
                        };
                        break;
                    }
                }
                let extra = |before: u64, entry: u32| {
                    (before & ((1 << (entry & 63)) - 1)) >> (entry >> 8 & 31)
                };
                let length = (entry >> 16) as usize + extra(before, entry) as usize;
                refill!();
                let mut entry = self.distances[(held & DISTANCE_MASK) as usize];
                if entry & OTHER != 0 {
                    if entry & LONGER == 0 {
                        end = Err(BAD_CODE);
                        break;
                    }
                    held >>= DISTANCE_BITS;
                    count -= DISTANCE_BITS as u32;
                    let index = held & ((1 << (entry >> 8 & 31)) - 1);
                    entry = self.distances[(entry >> 16 & 0x3fff) as usize + index as usize];
                    if entry & OTHER != 0 {
                        end = Err(BAD_CODE);
                        break;
                    }
                }
                let distance = (entry >> 16) as usize + extra(held, entry) as usize;
                held >>= entry & 63;
                count -= entry & 0xff;
                if distance > to {
                    end = Err(BAD_DISTANCE);
                    break;
                }
                // SAFETY: distance was checked against the initialized prefix.
                // Length codes produce 3..=258 and OUT covers the entire match.
                unsafe { copy_over(dst.add(to), distance, length) };
                to += length;
            }
            // Up to 63 bits may be held, of which the bytes are loaded again.
            let whole = count / 8;
            (bits.at, bits.count) = (at - whole as usize, count % 8);
            bits.held = held & ((1 << bits.count) - 1);
            if end? {
                return Ok(to);
            }
        }
        self.careful(bits, out, to)
    }

    /// [`Inflater::fast`] a symbol at a time, with every check.
    fn careful(&self, bits: &mut Bits<'_>, out: &mut [u8], mut to: usize) -> Result<usize, Error> {
        let symbol = |bits: &mut Bits<'_>, table: &[u32], first: usize| {
            bits.refill();
            let mut entry = table[(bits.held & ((1 << first) - 1)) as usize];
            if entry & OTHER != 0 && entry & LONGER != 0 {
                bits.take(first as u32);
                let index = bits.held & ((1 << (entry >> 8 & 31)) - 1);
                entry = table[(entry >> 16 & 0x3fff) as usize + index as usize];
            }
            let taken = bits.take(entry & 0xff);
            if bits.overrun() {
                return Err(TRUNCATED);
            }
            Ok((entry, (entry >> 16 & 0x7fff) + (taken >> (entry >> 8 & 31))))
        };
        loop {
            let (entry, value) = symbol(bits, &self.literals, LITERAL_BITS)?;
            if entry & LITERAL != 0 {
                *out.get_mut(to).ok_or(FULL)? = (entry >> 16) as u8;
                to += 1;
                continue;
            }
            if entry & OTHER != 0 {
                return if entry & END != 0 {
                    Ok(to)
                } else {
                    Err(BAD_CODE)
                };
            }
            let length = value as usize;
            let (entry, value) = symbol(bits, &self.distances, DISTANCE_BITS)?;
            if entry & OTHER != 0 {
                return Err(BAD_CODE);
            }
            let distance = value as usize;
            if distance > to {
                return Err(BAD_DISTANCE);
            }
            if length > out.len() - to {
                return Err(FULL);
            }
            for k in to..to + length {
                out[k] = out[k - distance];
            }
            to += length;
        }
    }
}

/// Expands a match without touching the bytes that follow it. An in-place
/// destination may be larger than the stream, and the next bytes can belong
/// to an adjacent region of a shared page.
///
/// # Safety
/// `to` points at `length` writable bytes (3 to 258). There are at least
/// `distance` initialized bytes immediately before it, inside the same
/// allocation, and `distance` is nonzero.
#[inline(always)]
unsafe fn copy_over(to: *mut u8, distance: usize, length: usize) {
    debug_assert!((3..=258).contains(&length) && distance != 0);
    // SAFETY: the source of each copy starts at least its width before the
    // destination. A final overlapping store repeats exactly the same bytes,
    // starting at a position the earlier stores already reached.
    unsafe {
        let from = to.sub(distance);
        if distance >= 16 && length >= 16 {
            let last = length - 16;
            let mut k = 0;
            while k < last {
                std::ptr::copy_nonoverlapping(from.add(k), to.add(k), 16);
                k += 16;
            }
            std::ptr::copy_nonoverlapping(from.add(last), to.add(last), 16);
        } else if distance >= 8 && length >= 8 {
            let last = length - 8;
            let mut k = 0;
            while k < last {
                std::ptr::copy_nonoverlapping(from.add(k), to.add(k), 8);
                k += 8;
            }
            std::ptr::copy_nonoverlapping(from.add(last), to.add(last), 8);
        } else if distance >= 4 && (4..8).contains(&length) {
            std::ptr::copy_nonoverlapping(from, to, 4);
            std::ptr::copy_nonoverlapping(from.add(length - 4), to.add(length - 4), 4);
        } else if distance == 1 {
            to.write_bytes(from.read(), length);
        } else if length == 3 {
            std::ptr::copy_nonoverlapping(from, to, 2);
            to.add(2).write(from.add(2).read());
        } else {
            // Short repeating pattern. Reuse an initialized prefix, doubling
            // the copy size until the requested length is reached.
            let mut available = distance.min(length);
            std::ptr::copy_nonoverlapping(from, to, available);
            while available < length {
                let take = available.min(length - available);
                std::ptr::copy_nonoverlapping(to, to.add(available), take);
                available += take;
            }
        }
    }
}

/// The checksum at the end of a zlib stream.
fn adler32(data: &[u8]) -> u32 {
    const BASE: u32 = 65521;
    /// Bytes per column sum: 32 columns, whose sums of 256 bytes fit 16 bits.
    const ROW: usize = 32;
    const ROWS: usize = 128;
    let (mut a, mut b) = (1u32, 0u32);
    let (blocks, tail) = data.as_chunks::<{ ROW * ROWS }>();
    for block in blocks {
        // b gains a before every byte: a at the start of the block once per
        // byte, a row's sum once per byte of the rows after it, and a byte
        // once for itself and for every byte after it in its row.
        let mut columns = [0u16; ROW];
        let (mut sum, mut sums) = (0u32, 0u32);
        for row in block.as_chunks::<ROW>().0 {
            sums += sum;
            let mut own = 0u16;
            for (column, &byte) in columns.iter_mut().zip(row) {
                *column += u16::from(byte);
                own += u16::from(byte);
            }
            sum += u32::from(own);
        }
        let within: u32 = columns
            .iter()
            .enumerate()
            .map(|(k, &c)| (ROW - k) as u32 * u32::from(c))
            .sum();
        b = (b + a * (ROW * ROWS) as u32 % BASE + sums % BASE * ROW as u32 + within) % BASE;
        a = (a + sum) % BASE;
    }
    for &byte in tail {
        a += u32::from(byte);
        b += a;
    }
    ((b % BASE) << 16) | (a % BASE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deflate(data: &[u8], level: i32) -> Vec<u8> {
        let mut out = vec![0; data.len() + data.len() / 8 + 1000];
        let mut d = zlib_rs::Deflate::new(level, true, 15);
        d.compress(data, &mut out, zlib_rs::DeflateFlush::Finish)
            .unwrap();
        out.truncate(d.total_out() as usize);
        out
    }

    /// What the decoder in use so far makes of a stream.
    fn reference(src: &[u8], out: &mut [u8]) -> Option<usize> {
        let mut d = zlib_rs::Inflate::new(true, 15);
        match d.decompress(src, out, zlib_rs::InflateFlush::Finish) {
            Ok(zlib_rs::Status::StreamEnd) => Some(d.total_out() as usize),
            _ => None,
        }
    }

    struct Noise(u64);

    impl Noise {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    /// Data of several kinds: `kind` picks how predictable it is.
    fn data(kind: usize, size: usize, noise: &mut Noise) -> Vec<u8> {
        let mut v = Vec::with_capacity(size + 300);
        while v.len() < size {
            let r = noise.next();
            match kind {
                0 => v.push(r as u8),
                1 => v.push(0),
                // Skewed bytes: long codes for the rare ones.
                2 => v.push(((r as u8).leading_zeros() as u8 * 31) ^ ((r >> 60) as u8 / 15)),
                // Matches of every length at every distance, near ones often.
                3 if v.len() > 40 && r & 3 != 0 => {
                    let far = 1usize << (r >> 8 & 15);
                    let distance = (1 + (r >> 16) as usize % far).min(v.len());
                    for _ in 0..3 + (r >> 40) as usize % 300 {
                        v.push(v[v.len() - distance]);
                    }
                }
                4 => v.extend(((v.len() as f32 * 0.01).sin() * 9.0).to_le_bytes()),
                5 => v.extend(((v.len() / 7) as u32 ^ (r as u32 & 0x101)).to_le_bytes()),
                _ => v.push((r % 23) as u8 + b'a'),
            }
        }
        v.truncate(size);
        v
    }

    #[test]
    fn padded_stream_does_not_change_the_unused_tail_of_a_page() {
        let mut inflater = Inflater::default();
        for distance in [1usize, 2, 3, 5, 7, 8, 9, 15, 16, 23, 31, 128] {
            for size in [11, 99, 4097, 65535] {
                let input: Vec<u8> = (0..size).map(|k| (k % distance) as u8).collect();
                let mut src = deflate(&input, 6);
                src.extend([0; 128]);
                let mut out = vec![0xa7; size + 512];
                assert_eq!(inflater.decode(&src, &mut out), Ok(size));
                assert_eq!(out[..size], input);
                assert!(
                    out[size..].iter().all(|&b| b == 0xa7),
                    "changed a byte after {size} bytes, distance {distance}"
                );
            }
        }
    }

    #[test]
    fn match_copy_writes_exactly_the_promised_bytes() {
        for distance in 1..=64 {
            for length in 3..=258 {
                let mut buf = [0x99u8; 64 + 258 + 32];
                for (i, b) in buf[..64].iter_mut().enumerate() {
                    *b = i as u8;
                }
                // SAFETY: the initialized prefix has distance bytes and there is
                // space for the entire match, with sentinels behind it.
                unsafe { copy_over(buf.as_mut_ptr().add(64), distance, length) };
                for i in 0..length {
                    assert_eq!(buf[64 + i] as usize, 64 - distance + i % distance);
                }
                assert!(
                    buf[64 + length..].iter().all(|&b| b == 0x99),
                    "overwrote the tail, distance {distance} length {length}"
                );
            }
        }
    }

    #[test]
    fn streams_of_every_level_and_kind_decode() {
        let mut inflater = Inflater::default();
        let mut noise = Noise(0x2545_f491_4f6c_dd1d);
        for size in [0, 1, 2, 3, 30, 258, 1000, 5000, 65536, 300_000] {
            for kind in 0..7 {
                let want = data(kind, size, &mut noise);
                for level in [0, 1, 2, 4, 6, 9] {
                    let src = deflate(&want, level);
                    for room in [0, 1, 400] {
                        let mut got = vec![0xaa; size + room];
                        let n = inflater.decode(&src, &mut got);
                        assert_eq!(n, Ok(size), "kind {kind}, level {level}, {size} bytes");
                        assert!(
                            got[size..].iter().all(|&b| b == 0xaa),
                            "changed unused tail"
                        );
                        assert!(
                            got[..size] == want,
                            "kind {kind}, level {level}, {size} bytes"
                        );
                    }
                    if size > 0 {
                        let mut small = vec![0; size - 1];
                        assert!(inflater.decode(&src, &mut small).is_err());
                    }
                }
            }
        }
    }

    /// Broken streams end the same way as in the decoder in use so far: both
    /// refuse, or both give the same bytes.
    #[test]
    fn broken_streams_end_as_in_the_reference() {
        let mut inflater = Inflater::default();
        let mut noise = Noise(0x9e37_79b9_7f4a_7c15);
        for round in 0..6000 {
            let size = [40, 700, 9000][round % 3];
            let mut src = deflate(&data(round % 7, size, &mut noise), [1, 6, 9][round / 7 % 3]);
            // Rarely the checksum too, so that a wrong byte can get through.
            match round % 4 {
                0 => src.truncate(noise.next() as usize % src.len()),
                1 => src.extend([1, 2, 3]),
                _ => {
                    for _ in 0..1 + noise.next() % 3 {
                        let at = noise.next() as usize % src.len();
                        src[at] ^= 1 << (noise.next() % 8);
                    }
                }
            }
            let (mut got, mut want) = (vec![0; size + 64], vec![0; size + 64]);
            let g = inflater.decode(&src, &mut got).ok();
            let w = reference(&src, &mut want);
            assert_eq!(g, w, "round {round}");
            if let Some(n) = w {
                assert!(got[..n] == want[..n], "round {round}");
            }
        }
    }

    /// Bits of a stream, lowest first.
    #[derive(Default)]
    struct Writer(Vec<u8>, u32);

    impl Writer {
        fn put(&mut self, v: u32, n: u32) {
            for k in 0..n {
                if self.1.is_multiple_of(8) {
                    self.0.push(0);
                }
                *self.0.last_mut().unwrap() |= ((v >> k & 1) as u8) << (self.1 % 8);
                self.1 += 1;
            }
        }
    }

    /// Code lengths of `count` of `alphabet` symbols that fill the code space:
    /// leaves of a tree grown at random, some of its branches deep.
    fn full_code(alphabet: usize, count: usize, noise: &mut Noise) -> Vec<u8> {
        let mut leaves = vec![0u8];
        let deep = noise.next().is_multiple_of(3);
        while leaves.len() < count {
            let r = noise.next() as usize;
            let k = if deep && r & 3 != 0 {
                leaves.len() - 1
            } else {
                (r >> 2) % leaves.len()
            };
            if leaves[k] < 15 {
                leaves[k] += 1;
                leaves.push(leaves[k]);
            }
        }
        let mut lengths = vec![0; alphabet];
        for n in leaves {
            loop {
                let s = noise.next() as usize % alphabet;
                if lengths[s] == 0 {
                    lengths[s] = n;
                    break;
                }
            }
        }
        lengths
    }

    /// Blocks with codes of every shape (long ones, sparse alphabets, one
    /// symbol, a length too many or too few) and noise for data decode, or
    /// are refused, as in the reference.
    #[test]
    fn codes_of_every_shape_decode_as_in_the_reference() {
        let mut inflater = Inflater::default();
        let mut noise = Noise(0x0123_4567_89ab_cdef);
        let (mut wrote, mut whole) = (0, 0);
        for round in 0..20_000 {
            let pick = |noise: &mut Noise, most: u64| 2 + (noise.next() % most) as usize;
            let count = pick(&mut noise, [6, 60, 284][round % 3]);
            let mut literals = full_code(286, count, &mut noise);
            let count = [1, 2, 9, 30][(noise.next() % 4) as usize];
            let mut distances = full_code(30, count, &mut noise);
            if count == 1 {
                // One symbol: of one bit, or none.
                let n = (noise.next() % 2) as u8;
                distances.fill(0);
                distances[(noise.next() % 30) as usize] = n;
            }
            if round % 8 != 0 && literals[256] == 0 {
                let s = literals.iter().position(|&n| n != 0).unwrap();
                literals.swap(s, 256);
            }
            if round % 16 == 1 {
                let table = if noise.next().is_multiple_of(2) {
                    &mut literals
                } else {
                    &mut distances
                };
                let s = noise.next() as usize % table.len();
                table[s] = (noise.next() % 16) as u8;
            }
            // A last block; the codes for lengths are 0 to 15 in four bits.
            let mut w = Writer::default();
            w.put(0b101, 3);
            w.put(286 - 257, 5);
            w.put(30 - 1, 5);
            w.put(19 - 4, 4);
            for s in ORDER {
                w.put(if s < 16 { 4 } else { 0 }, 3);
            }
            for &n in literals.iter().chain(&distances) {
                w.put(u32::from(n).reverse_bits() >> 28, 4);
            }
            let size = noise.next() % 900;
            for _ in 0..size {
                w.put(noise.next() as u32 & 0xff, 8);
            }
            let mut src = vec![0x78, 0x9c];
            src.extend(w.0);
            // The reference stops at the end of the block, for its checksum.
            let mut want = vec![0; 5000];
            let mut d = zlib_rs::Inflate::new(true, 15);
            let end = d.decompress(&src, &mut want, zlib_rs::InflateFlush::Finish);
            let done = d.total_out() as usize;
            let mut ours = src.clone();
            if end.is_err() || done < want.len() {
                // Give it the right one wherever that is: the last four bytes
                // it read, if it got so far.
                let at = d.total_in() as usize;
                if at >= 6 && at <= src.len() {
                    ours[at - 4..at].copy_from_slice(&adler32(&want[..done]).to_be_bytes());
                }
            }
            let mut got = vec![0; 5000];
            let mut again = vec![0; 5000];
            let g = inflater.decode(&ours, &mut got).ok();
            let w = reference(&ours, &mut again);
            assert_eq!(g, w, "round {round}");
            if let Some(n) = w {
                assert!(got[..n] == again[..n], "round {round}");
                wrote += n;
                whole += 1;
            }
        }
        assert!(
            whole > 2000 && wrote > 100_000,
            "{whole} streams, {wrote} bytes"
        );
    }

    #[test]
    fn checksums_match_a_byte_at_a_time() {
        let mut noise = Noise(7);
        for size in [0, 1, 31, 32, 4095, 4096, 4097, 70_000] {
            for full in [false, true] {
                let v: Vec<u8> = (0..size)
                    .map(|_| if full { 255 } else { noise.next() as u8 })
                    .collect();
                let (mut a, mut b) = (1u32, 0u32);
                for &byte in &v {
                    a = (a + u32::from(byte)) % 65521;
                    b = (b + a) % 65521;
                }
                assert_eq!(adler32(&v), b << 16 | a, "{size} bytes");
            }
        }
    }

    /// Throughput beside the decoder in use so far, on streams of a kind
    /// each and on any `.zlib` files in `MACBOX_ZLIB_CASES`:
    /// `cargo test --release -p gdk-formats inflate_throughput -- --ignored --nocapture`.
    #[test]
    #[ignore = "benchmark"]
    fn inflate_throughput() {
        let mut noise = Noise(99);
        let mut cases: Vec<(String, Vec<u8>, usize)> = [2, 3, 4, 5, 6]
            .into_iter()
            .map(|kind| {
                let v = data(kind, 1 << 18, &mut noise);
                (format!("kind {kind}"), deflate(&v, 6), v.len())
            })
            .collect();
        if let Some(dir) = std::env::var_os("MACBOX_ZLIB_CASES") {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().is_some_and(|e| e == "zlib") {
                    let src = std::fs::read(&path).unwrap();
                    let mut out = vec![0; 64 << 20];
                    let size = reference(&src, &mut out).unwrap();
                    cases.push(("file".into(), src, size));
                }
            }
        }
        let mut totals = std::collections::BTreeMap::<String, [f64; 4]>::new();
        let mut inflater = Inflater::default();
        let mut old = zlib_rs::Inflate::new(true, 15);
        for (name, src, size) in &cases {
            let (mut a, mut b) = (vec![0; *size], vec![0; *size]);
            let runs = ((16 << 20) / (size + 1)).clamp(3, 2000);
            let started = std::time::Instant::now();
            for _ in 0..runs {
                old.reset(true);
                old.decompress(src, &mut a, zlib_rs::InflateFlush::Finish)
                    .unwrap();
            }
            let then = started.elapsed().as_secs_f64() / runs as f64;
            let started = std::time::Instant::now();
            for _ in 0..runs {
                inflater.decode(src, &mut b).unwrap();
            }
            let now = started.elapsed().as_secs_f64() / runs as f64;
            assert!(a == b);
            let t = totals.entry(name.clone()).or_default();
            for (t, v) in t
                .iter_mut()
                .zip([src.len() as f64, *size as f64, then, now])
            {
                *t += v;
            }
        }
        for (name, [packed, size, then, now]) in totals {
            println!(
                "{name}: {:.1} MB, packed to {:.0}%, {:.0} MB/s (before {:.0})",
                size / 1e6,
                packed / size * 100.0,
                size / now / 1e6,
                size / then / 1e6
            );
        }
    }
}
