//! Minimal zero-dependency QR Code SVG encoder (ISO/IEC 18004, Byte mode, ECC-L, Versions 1–9).
//!
//! Supports up to 230 UTF-8 bytes — comfortably fits DashBeam's 64-byte hex EndpointId
//! pairing tickets (Version 4) as well as custom-relay JSON tickets (Versions 5–9).

use std::fmt::Write as _;

struct VersionSpec {
    version: u8,
    size: usize,
    total_data_cw: usize,
    ec_cw_per_block: usize,
    blocks: usize,
    align: &'static [usize],
}

const VERSIONS_L: [VersionSpec; 9] = [
    VersionSpec {
        version: 1,
        size: 21,
        total_data_cw: 19,
        ec_cw_per_block: 7,
        blocks: 1,
        align: &[],
    },
    VersionSpec {
        version: 2,
        size: 25,
        total_data_cw: 34,
        ec_cw_per_block: 10,
        blocks: 1,
        align: &[6, 18],
    },
    VersionSpec {
        version: 3,
        size: 29,
        total_data_cw: 55,
        ec_cw_per_block: 15,
        blocks: 1,
        align: &[6, 22],
    },
    VersionSpec {
        version: 4,
        size: 33,
        total_data_cw: 80,
        ec_cw_per_block: 20,
        blocks: 1,
        align: &[6, 26],
    },
    VersionSpec {
        version: 5,
        size: 37,
        total_data_cw: 108,
        ec_cw_per_block: 26,
        blocks: 1,
        align: &[6, 30],
    },
    VersionSpec {
        version: 6,
        size: 41,
        total_data_cw: 136,
        ec_cw_per_block: 18,
        blocks: 2,
        align: &[6, 34],
    },
    VersionSpec {
        version: 7,
        size: 45,
        total_data_cw: 156,
        ec_cw_per_block: 20,
        blocks: 2,
        align: &[6, 22, 38],
    },
    VersionSpec {
        version: 8,
        size: 49,
        total_data_cw: 194,
        ec_cw_per_block: 24,
        blocks: 2,
        align: &[6, 24, 42],
    },
    VersionSpec {
        version: 9,
        size: 53,
        total_data_cw: 232,
        ec_cw_per_block: 30,
        blocks: 2,
        align: &[6, 26, 46],
    },
];

/// Encodes `payload` as a crisp inline SVG QR code with a 4-module quiet zone.
/// Returns `None` if `payload` exceeds Version 9-L byte capacity (230 bytes).
pub fn encode_svg(payload: &str) -> Option<String> {
    let bytes = payload.as_bytes();
    // Byte mode header is 4 bits mode + 8 bits length (for versions 1..=9) = 12 bits -> 2 bytes overhead.
    let spec = VERSIONS_L
        .iter()
        .find(|s| bytes.len() + 2 <= s.total_data_cw)?;

    let matrix = build_matrix(bytes, spec);
    let quiet = 4usize;
    let dim = spec.size + quiet * 2;
    let mut path = String::with_capacity(spec.size * spec.size * 6);
    for (r, row) in matrix.iter().enumerate() {
        for (c, &dark) in row.iter().enumerate() {
            if dark {
                let _ = write!(path, "M{} {}h1v1h-1z", c + quiet, r + quiet);
            }
        }
    }
    Some(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {dim} {dim}" shape-rendering="crispEdges" role="img" aria-label="Pairing QR code"><rect width="{dim}" height="{dim}" fill="#ffffff"/><path d="{path}" fill="#111111"/></svg>"##
    ))
}

fn build_matrix(payload: &[u8], spec: &VersionSpec) -> Vec<Vec<bool>> {
    let codewords = encode_codewords(payload, spec);
    let size = spec.size;
    let mut base = vec![vec![false; size]; size];
    let mut reserved = vec![vec![false; size]; size];

    place_finder(&mut base, &mut reserved, 0, 0);
    place_finder(&mut base, &mut reserved, size - 7, 0);
    place_finder(&mut base, &mut reserved, 0, size - 7);

    // Separators around finder patterns
    for i in 0..8 {
        set_reserved(&mut base, &mut reserved, 7, i, false);
        set_reserved(&mut base, &mut reserved, i, 7, false);
        set_reserved(&mut base, &mut reserved, size - 8, i, false);
        set_reserved(&mut base, &mut reserved, size - 1 - i, 7, false);
        set_reserved(&mut base, &mut reserved, 7, size - 1 - i, false);
        set_reserved(&mut base, &mut reserved, i, size - 8, false);
    }

    // Alignment patterns (skip corners overlapping finder patterns)
    for &r in spec.align {
        for &c in spec.align {
            if (r == 6 && (c == 6 || c == size - 7)) || (r == size - 7 && c == 6) {
                continue;
            }
            place_alignment(&mut base, &mut reserved, r, c);
        }
    }

    // Timing patterns
    for i in 8..(size - 8) {
        let dark = i % 2 == 0;
        set_reserved(&mut base, &mut reserved, 6, i, dark);
        set_reserved(&mut base, &mut reserved, i, 6, dark);
    }

    // Dark module
    set_reserved(
        &mut base,
        &mut reserved,
        4 * spec.version as usize + 9,
        8,
        true,
    );

    // Reserve format info areas (filled per mask below)
    reserve_format_bits(&mut reserved, size);

    // Place version info blocks for Versions 7..=9
    if spec.version >= 7 {
        place_version_info(&mut base, &mut reserved, size, spec.version);
    }

    // Place data bits in zigzag order
    let mut bit_idx = 0usize;
    let total_bits = codewords.len() * 8;
    let mut col = size as isize - 1;
    let mut going_up = true;
    while col > 0 {
        if col == 6 {
            col -= 1;
        }
        let rows: Box<dyn Iterator<Item = usize>> = if going_up {
            Box::new((0..size).rev())
        } else {
            Box::new(0..size)
        };
        for r in rows {
            for dx in [0isize, -1isize] {
                let c = (col + dx) as usize;
                if !reserved[r][c] {
                    let bit = if bit_idx < total_bits {
                        ((codewords[bit_idx / 8] >> (7 - (bit_idx % 8))) & 1) == 1
                    } else {
                        false
                    };
                    base[r][c] = bit;
                    bit_idx += 1;
                }
            }
        }
        going_up = !going_up;
        col -= 2;
    }

    // Pick lowest-penalty mask out of 0..8
    let mut best_matrix = base.clone();
    let mut best_penalty = u32::MAX;
    for mask in 0..8u8 {
        let mut candidate = base.clone();
        for (r, row) in candidate.iter_mut().enumerate() {
            for (c, cell) in row.iter_mut().enumerate() {
                if !reserved[r][c] && mask_bit(mask, r, c) {
                    *cell = !*cell;
                }
            }
        }
        write_format_bits(&mut candidate, size, mask);
        let p = penalty(&candidate);
        if p < best_penalty {
            best_penalty = p;
            best_matrix = candidate;
        }
    }
    best_matrix
}

fn encode_codewords(payload: &[u8], spec: &VersionSpec) -> Vec<u8> {
    let mut bits = Vec::with_capacity(spec.total_data_cw * 8);
    // Mode indicator: Byte = 0100
    push_bits(&mut bits, 0b0100, 4);
    // Character count indicator: 8 bits for versions 1..=9
    push_bits(&mut bits, payload.len() as u32, 8);
    for &b in payload {
        push_bits(&mut bits, b as u32, 8);
    }

    let capacity_bits = spec.total_data_cw * 8;
    let terminator = (capacity_bits - bits.len()).min(4);
    push_bits(&mut bits, 0, terminator);
    while bits.len() % 8 != 0 {
        bits.push(false);
    }

    let mut data = Vec::with_capacity(spec.total_data_cw);
    for chunk in bits.chunks(8) {
        let mut byte = 0u8;
        for &b in chunk {
            byte = (byte << 1) | u8::from(b);
        }
        data.push(byte);
    }

    const PAD: [u8; 2] = [0xEC, 0x11];
    let mut pad_idx = 0;
    while data.len() < spec.total_data_cw {
        data.push(PAD[pad_idx % 2]);
        pad_idx += 1;
    }

    // Split into equal blocks (Versions 1..=6 ECC-L all divide evenly into `spec.blocks`)
    let block_data_len = spec.total_data_cw / spec.blocks;
    let mut data_blocks = Vec::with_capacity(spec.blocks);
    let mut ec_blocks = Vec::with_capacity(spec.blocks);
    for chunk in data.chunks(block_data_len) {
        data_blocks.push(chunk.to_vec());
        ec_blocks.push(rs_encode(chunk, spec.ec_cw_per_block));
    }

    // Interleave data codewords, then EC codewords
    let mut out = Vec::with_capacity(spec.total_data_cw + spec.blocks * spec.ec_cw_per_block);
    for i in 0..block_data_len {
        for block in &data_blocks {
            out.push(block[i]);
        }
    }
    for i in 0..spec.ec_cw_per_block {
        for block in &ec_blocks {
            out.push(block[i]);
        }
    }
    out
}

fn push_bits(out: &mut Vec<bool>, val: u32, len: usize) {
    for i in (0..len).rev() {
        out.push(((val >> i) & 1) == 1);
    }
}

fn set_reserved(
    base: &mut [Vec<bool>],
    reserved: &mut [Vec<bool>],
    r: usize,
    c: usize,
    dark: bool,
) {
    base[r][c] = dark;
    reserved[r][c] = true;
}

fn place_finder(base: &mut [Vec<bool>], reserved: &mut [Vec<bool>], r0: usize, c0: usize) {
    for dr in 0..7 {
        for dc in 0..7 {
            let border = dr == 0 || dr == 6 || dc == 0 || dc == 6;
            let center = (2..=4).contains(&dr) && (2..=4).contains(&dc);
            set_reserved(base, reserved, r0 + dr, c0 + dc, border || center);
        }
    }
}

fn place_alignment(base: &mut [Vec<bool>], reserved: &mut [Vec<bool>], cr: usize, cc: usize) {
    for dr in 0..5 {
        for dc in 0..5 {
            let border = dr == 0 || dr == 4 || dc == 0 || dc == 4;
            let center = dr == 2 && dc == 2;
            set_reserved(base, reserved, cr - 2 + dr, cc - 2 + dc, border || center);
        }
    }
}

fn reserve_format_bits(reserved: &mut [Vec<bool>], size: usize) {
    for (i, row) in reserved.iter_mut().enumerate().take(9) {
        if i != 6 {
            row[8] = true;
        }
    }
    for (i, cell) in reserved[8].iter_mut().enumerate().take(9) {
        if i != 6 {
            *cell = true;
        }
    }
    for cell in reserved[8].iter_mut().take(size).skip(size - 8) {
        *cell = true;
    }
    for row in reserved.iter_mut().take(size).skip(size - 7) {
        row[8] = true;
    }
}

fn version_bits(version: u8) -> u32 {
    let data = u32::from(version);
    let mut rem = data << 12;
    const GEN: u32 = 0x1F25;
    for i in (0..6).rev() {
        if ((rem >> (i + 12)) & 1) == 1 {
            rem ^= GEN << i;
        }
    }
    (data << 12) | rem
}

fn place_version_info(base: &mut [Vec<bool>], reserved: &mut [Vec<bool>], size: usize, version: u8) {
    let bits = version_bits(version);
    for i in 0..18usize {
        let dark = ((bits >> i) & 1) == 1;
        // Bottom-left 3x6 block
        set_reserved(base, reserved, size - 11 + (i % 3), i / 3, dark);
        // Top-right 6x3 block
        set_reserved(base, reserved, i / 3, size - 11 + (i % 3), dark);
    }
}

fn format_bits(mask: u8) -> u16 {
    // ECC Level L = 01
    let data = ((0b01u16) << 3) | u16::from(mask & 0b111);
    let mut rem = data << 10;
    const GEN: u16 = 0b101_0011_0111;
    for i in (0..5).rev() {
        if ((rem >> (i + 10)) & 1) == 1 {
            rem ^= GEN << i;
        }
    }
    ((data << 10) | rem) ^ 0b101_0100_0001_0010
}

fn write_format_bits(m: &mut [Vec<bool>], size: usize, mask: u8) {
    let bits = format_bits(mask);
    let bit = |i: usize| ((bits >> i) & 1) == 1;

    // Copy 1: around top-left finder
    let tl_row_cols = [0, 1, 2, 3, 4, 5, 7, 8];
    for (idx, &c) in tl_row_cols.iter().enumerate() {
        m[8][c] = bit(14 - idx);
    }
    let tl_col_rows = [7, 5, 4, 3, 2, 1, 0];
    for (idx, &r) in tl_col_rows.iter().enumerate() {
        m[r][8] = bit(6 - idx);
    }

    // Copy 2: bottom-left vertical & top-right horizontal
    for i in 0..7 {
        m[size - 1 - i][8] = bit(14 - i);
    }
    for i in 0..8 {
        m[8][size - 8 + i] = bit(7 - i);
    }
}

fn mask_bit(mask: u8, r: usize, c: usize) -> bool {
    match mask {
        0 => (r + c).is_multiple_of(2),
        1 => r.is_multiple_of(2),
        2 => c.is_multiple_of(3),
        3 => (r + c).is_multiple_of(3),
        4 => ((r / 2) + (c / 3)).is_multiple_of(2),
        5 => ((r * c) % 2) + ((r * c) % 3) == 0,
        6 => (((r * c) % 2) + ((r * c) % 3)).is_multiple_of(2),
        _ => (((r + c) % 2) + ((r * c) % 3)).is_multiple_of(2),
    }
}

fn penalty(m: &[Vec<bool>]) -> u32 {
    let n = m.len();
    let mut score = 0u32;

    // N1: runs of 5+ identical modules
    for row in m.iter().take(n) {
        let mut run = 1u32;
        for c in 1..n {
            if row[c] == row[c - 1] {
                run += 1;
            } else {
                if run >= 5 {
                    score += 3 + (run - 5);
                }
                run = 1;
            }
        }
        if run >= 5 {
            score += 3 + (run - 5);
        }
    }
    for c in 0..n {
        let mut run = 1u32;
        let mut prev = m[0][c];
        for row in m.iter().take(n).skip(1) {
            if row[c] == prev {
                run += 1;
            } else {
                if run >= 5 {
                    score += 3 + (run - 5);
                }
                run = 1;
                prev = row[c];
            }
        }
        if run >= 5 {
            score += 3 + (run - 5);
        }
    }

    // N2: 2x2 blocks of same color
    for r in 0..(n - 1) {
        for c in 0..(n - 1) {
            let v = m[r][c];
            if m[r][c + 1] == v && m[r + 1][c] == v && m[r + 1][c + 1] == v {
                score += 3;
            }
        }
    }

    // N4: dark module balance
    let dark: usize = m.iter().flatten().filter(|&&b| b).count();
    let percent = (dark * 100) / (n * n);
    let prev = (percent / 5) * 5;
    let next = prev + 5;
    let dev = prev.abs_diff(50).min(next.abs_diff(50)) / 5;
    score += (dev as u32) * 10;

    score
}

fn gf_mul(a: u8, b: u8) -> u8 {
    let mut x = a;
    let mut y = b;
    let mut res = 0u8;
    while y != 0 {
        if (y & 1) != 0 {
            res ^= x;
        }
        let carry = (x & 0x80) != 0;
        x <<= 1;
        if carry {
            x ^= 0x1D;
        }
        y >>= 1;
    }
    res
}

fn gf_exp(pow: usize) -> u8 {
    let mut val = 1u8;
    for _ in 0..pow {
        val = gf_mul(val, 2);
    }
    val
}

fn rs_generator(degree: usize) -> Vec<u8> {
    let mut g = vec![1u8];
    for i in 0..degree {
        let factor = gf_exp(i);
        let mut next = vec![0u8; g.len() + 1];
        for (idx, &coeff) in g.iter().enumerate() {
            next[idx] ^= coeff;
            next[idx + 1] ^= gf_mul(coeff, factor);
        }
        g = next;
    }
    g
}

fn rs_encode(data: &[u8], ec_len: usize) -> Vec<u8> {
    let gen = rs_generator(ec_len);
    let mut rem = vec![0u8; ec_len];
    for &b in data {
        let factor = b ^ rem[0];
        rem.remove(0);
        rem.push(0);
        if factor != 0 {
            for i in 0..ec_len {
                rem[i] ^= gf_mul(gen[i + 1], factor);
            }
        }
    }
    rem
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_endpoint_id_as_version_4_svg() {
        let id = "a".repeat(64);
        let svg = encode_svg(&id).expect("64-byte endpoint id fits in V4-L");
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("viewBox=\"0 0 41 41\"")); // 33 + 2*4 quiet zone
        assert!(svg.ends_with("</svg>"));
    }

    #[test]
    fn encodes_custom_relay_ticket_as_version_8_svg() {
        let ticket = "t".repeat(160);
        let svg = encode_svg(&ticket).expect("160-byte ticket fits in V8-L");
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("viewBox=\"0 0 57 57\"")); // 49 + 2*4 quiet zone
        assert!(svg.ends_with("</svg>"));
    }

    #[test]
    fn version_bits_match_iso_table_for_version_7() {
        // ISO/IEC 18004 Annex D: Version 7 -> 0x07C94
        assert_eq!(version_bits(7), 0x07C94);
    }

    #[test]
    fn rejects_payload_over_v9_capacity() {
        let big = "x".repeat(231);
        assert!(encode_svg(&big).is_none());
    }

    #[test]
    fn reed_solomon_syndrome_is_zero() {
        let data = b"hello world";
        let ec = rs_encode(data, 10);
        assert_eq!(ec.len(), 10);
        let mut poly = Vec::from(&data[..]);
        poly.extend_from_slice(&ec);
        // Evaluate at alpha^0 .. alpha^9
        for root in 0..10 {
            let x = gf_exp(root);
            let mut acc = 0u8;
            for &c in &poly {
                acc = gf_mul(acc, x) ^ c;
            }
            assert_eq!(acc, 0, "syndrome failed at root {root}");
        }
    }

    #[test]
    fn format_bits_match_iso_table_for_level_l_mask_0() {
        // ISO/IEC 18004 Table C.1: ECC L (01), mask 0 (000) -> 0x77C4
        assert_eq!(format_bits(0), 0x77C4);
    }

    #[test]
    fn matrix_has_finders_timing_and_dark_module() {
        let spec = &VERSIONS_L[3]; // V4
        let m = build_matrix(&[0xab; 64], spec);
        assert_eq!(m.len(), 33);
        // Top-left finder corners
        assert!(m[0][0] && m[0][6] && m[6][0] && m[6][6] && m[3][3]);
        // Dark module at (4*4+9, 8) = (25, 8)
        assert!(m[25][8]);
        // Timing pattern alternating at row 6 (cols 8..size-8; col 8 is format bit)
        assert!(m[6][10] && !m[6][11] && m[6][12]);
    }
}
