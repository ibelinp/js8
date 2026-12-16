//! Checksums appended to buffered commands (spec §4.11).

const ALPHABET41: &[u8; 41] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ+-./?";

fn base41_16(v: u32) -> String {
    [v / 1681, (v / 41) % 41, v % 41]
        .iter()
        .map(|&d| ALPHABET41[d as usize] as char)
        .collect()
}

fn crc16_kermit(data: &[u8]) -> u32 {
    let mut crc = 0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0x8408
            } else {
                crc >> 1
            };
        }
    }
    crc
}

fn crc32_bzip2(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= (b as u32) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04C1_1DB7
            } else {
                crc << 1
            };
        }
    }
    !crc
}

/// 3-character checksum (CRC-16/KERMIT in base 41) used by most buffered
/// commands.
pub fn checksum16(text: &str) -> String {
    base41_16(crc16_kermit(&crate::data::to_latin1(text)))
}

/// 6-character checksum (CRC-32/BZIP2, two base-41 halves).
pub fn checksum32(text: &str) -> String {
    let v = crc32_bzip2(&crate::data::to_latin1(text));
    base41_16(v >> 16) + &base41_16(v & 0xFFFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_reference_vectors() {
        assert_eq!(crc16_kermit(b"HELLO WORLD"), 9071);
        assert_eq!(checksum16("HELLO WORLD"), "5GA");
        assert_eq!(crc32_bzip2(b"HELLO WORLD"), 2533072681);
        assert_eq!(checksum32("HELLO WORLD"), "M?TO9W");
        assert_eq!(checksum16("TEST MESSAGE 123"), "B-U");
        assert_eq!(checksum32("TEST MESSAGE 123"), "G09SDT");
    }
}
