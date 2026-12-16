//! Lossless packing of what a recording keeps.
//!
//! From one picture of a chunk (or list of particles) to the next little changes. So each is kept
//! as its difference from a key, a picture at most `KEY_EVERY` versions older that is kept whole:
//! any of them can be had in two steps. What is left is mostly zeros and small numbers. Those are
//! written in blocks with as many bits as the largest of a block needs.

const BLOCK: usize = 32;

/// Versions that share a key.
pub const KEY_EVERY: u8 = 16;

/// What the bytes are written as the difference from.
#[derive(Clone, Copy, PartialEq)]
enum From {
    Nothing = 0,
    /// The byte before.
    Last = 1,
    /// The same byte of the key.
    Key = 2,
}

/// Small numbers of either sign as small numbers.
fn fold(d: u8) -> u8 {
    let d = d as i8;
    ((d << 1) ^ (d >> 7)) as u8
}

fn unfold(d: u8) -> u8 {
    (d >> 1) ^ (d & 1).wrapping_neg()
}

fn write(plain: &[u8], from: From, key: &[u8], out: &mut Vec<u8>) {
    out.push(from as u8);
    let mut zeros = 0usize;
    let mut last = 0;
    let flush = |zeros: &mut usize, out: &mut Vec<u8>| {
        while *zeros > 0 {
            let n = (*zeros).min(128);
            out.push(0x80 | (n - 1) as u8);
            *zeros -= n;
        }
    };
    for (n, block) in plain.chunks(BLOCK).enumerate() {
        let mut d = [0u8; BLOCK];
        match from {
            From::Nothing => {
                if block.iter().fold(0, |a, b| a | b) == 0 {
                    zeros += 1;
                    continue;
                }
                d[..block.len()].copy_from_slice(block);
            }
            From::Last => {
                d[0] = block[0].wrapping_sub(last);
                for ((d, &x), &before) in d[1..].iter_mut().zip(&block[1..]).zip(block) {
                    *d = x.wrapping_sub(before);
                }
                last = block[block.len() - 1];
            }
            From::Key => {
                let key = &key[n * BLOCK..];
                for ((d, &x), &k) in d.iter_mut().zip(block).zip(key) {
                    *d = x.wrapping_sub(k);
                }
            }
        }
        d = d.map(fold);
        let all = d.iter().fold(0, |a, b| a | b);
        if all == 0 {
            zeros += 1;
            continue;
        }
        let mut mask = 0u32;
        for (i, d) in d.iter().enumerate() {
            mask |= ((*d != 0) as u32) << i;
        }
        flush(&mut zeros, out);
        let bits = 8 - all.leading_zeros() as usize;
        let some = mask.count_ones() as usize;
        let sparse = 4 + (some * bits).div_ceil(8) < 4 * bits;
        out.push(bits as u8 | (sparse as u8) << 4);
        if sparse {
            out.extend(mask.to_le_bytes());
        }
        let (mut word, mut have) = (0u64, 0);
        for &d in d.iter().filter(|d| !sparse || **d != 0) {
            word |= (d as u64) << have;
            have += bits;
            while have >= 8 {
                out.push(word as u8);
                word >>= 8;
                have -= 8;
            }
        }
        if have > 0 {
            out.push(word as u8);
        }
    }
    flush(&mut zeros, out);
}

/// Pack `plain`, as the difference from `key` if there is one (of the same length) and it helps, or
/// else each byte as the difference from the one before.
pub fn pack(plain: &[u8], key: Option<&[u8]>) -> Box<[u8]> {
    let mut best = Vec::new();
    if let Some(key) = key {
        write(plain, From::Key, key, &mut best);
        // (Looking on costs time and gains little.)
        if best.len() * 8 < plain.len() {
            return best.into();
        }
    }
    let mut other = Vec::new();
    write(plain, From::Last, &[], &mut other);
    if best.is_empty() || other.len() < best.len() {
        best = other;
    }
    best.into()
}

/// The same without a key and without looking for the best way: for what has no shape to it but is
/// mostly zeros.
pub fn pack_sparse(plain: &[u8]) -> Box<[u8]> {
    let mut out = Vec::with_capacity(plain.len() / 2);
    write(plain, From::Nothing, &[], &mut out);
    out.into()
}

/// What was packed into `data`, `len` bytes, with the same key.
pub fn unpack(data: &[u8], len: usize, key: Option<&[u8]>) -> Vec<u8> {
    let mut plain = vec![0u8; len];
    let (from, mut data) = (data[0], &data[1..]);
    let mut at = 0;
    while at < len {
        let head = data[0];
        data = &data[1..];
        if head & 0x80 > 0 {
            at += BLOCK * ((head & 0x7f) as usize + 1);
            continue;
        }
        let bits = (head & 15) as usize;
        let mut mask = u32::MAX;
        if head & 16 > 0 {
            mask = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
            data = &data[4..];
        }
        let (mut word, mut have) = (0u64, 0);
        let mut next = 0;
        while mask != 0 {
            let i = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            while have < bits {
                word |= (data[next] as u64) << have;
                next += 1;
                have += 8;
            }
            let d = (word & ((1 << bits) - 1)) as u8;
            word >>= bits;
            have -= bits;
            // (The last block can be short.)
            if let Some(p) = plain.get_mut(at + i) {
                *p = unfold(d);
            }
        }
        data = &data[next..];
        at += BLOCK;
    }
    if from == From::Last as u8 {
        let mut last = 0u8;
        for p in &mut plain {
            last = last.wrapping_add(*p);
            *p = last;
        }
    } else if from == From::Key as u8 {
        let key = key.expect("packed with a key");
        for (p, k) in plain.iter_mut().zip(key) {
            *p = p.wrapping_add(*k);
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::SimRng;

    /// Whatever goes in comes out again, at any length, with a key and without.
    #[test]
    fn packing_loses_nothing() {
        let mut rng = SimRng::new(3);
        let mut below = |n: u32| (rng.f32() * n as f32) as u32;
        for len in [1, 31, 32, 33, 1024, 6144, 5000] {
            for (often, top) in [(0, 1), (2, 3), (10, 20), (50, 256), (100, 256), (100, 5)] {
                let key: Vec<u8> = (0..len).map(|i| (i / 40) as u8 ^ 0x5a).collect();
                let mut x = key.clone();
                for v in &mut x {
                    if below(100) < often {
                        *v = v.wrapping_add(below(top) as u8).wrapping_sub(top as u8 / 2);
                    }
                }
                for key in [None, Some(&key[..])] {
                    let p = pack(&x, key);
                    assert_eq!(unpack(&p, len, key), x, "{len} {often} {top}");
                    assert!(p.len() <= len + len / 32 + 6, "{} of {len}", p.len());
                }
                assert_eq!(unpack(&pack_sparse(&x), len, None), x);
                if often < 5 {
                    assert!(pack(&x, Some(&key)).len() <= len / 10 + 8);
                }
            }
        }
    }
}
