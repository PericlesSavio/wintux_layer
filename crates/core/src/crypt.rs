//! The old ways to hide data that programs ask of Windows: MD5 (RFC 1321) and RC4. Neither is safe today.

/// The sum of the data, of 16 bytes.
pub fn md5(data: &[u8]) -> [u8; 16] {
    const TURNS: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
    let mut padded = data.to_vec();
    padded.push(0x80);
    padded.resize((data.len() + 9).next_multiple_of(64) - 8, 0);
    padded.extend_from_slice(&(data.len() as u64 * 8).to_le_bytes());

    let mut sum: [u32; 4] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476];
    for block in padded.as_chunks::<64>().0 {
        let words = block.as_chunks::<4>().0;
        let [mut a, mut b, mut c, mut d] = sum;
        for (at, sine) in SINES.iter().enumerate() {
            let (mixed, word) = match at / 16 {
                0 => (b & c | !b & d, at),
                1 => (d & b | !d & c, (5 * at + 1) % 16),
                2 => (b ^ c ^ d, (3 * at + 5) % 16),
                _ => (c ^ (b | !d), 7 * at % 16),
            };
            let added = a
                .wrapping_add(mixed)
                .wrapping_add(*sine)
                .wrapping_add(u32::from_le_bytes(words[word]))
                .rotate_left(TURNS[at / 16][at % 4]);
            (a, d, c, b) = (d, c, b, b.wrapping_add(added));
        }
        for (sum, more) in sum.iter_mut().zip([a, b, c, d]) {
            *sum = sum.wrapping_add(more);
        }
    }
    let mut bytes = [0; 16];
    for (bytes, sum) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(sum) {
        *bytes = sum.to_le_bytes();
    }
    bytes
}

/// The first 32 bits after the point of the sine of each step. Written, as games may lower the precision of the
/// processor, by which they would be other ones.
const SINES: [u32; 64] = [
    0xD76A_A478,
    0xE8C7_B756,
    0x2420_70DB,
    0xC1BD_CEEE,
    0xF57C_0FAF,
    0x4787_C62A,
    0xA830_4613,
    0xFD46_9501,
    0x6980_98D8,
    0x8B44_F7AF,
    0xFFFF_5BB1,
    0x895C_D7BE,
    0x6B90_1122,
    0xFD98_7193,
    0xA679_438E,
    0x49B4_0821,
    0xF61E_2562,
    0xC040_B340,
    0x265E_5A51,
    0xE9B6_C7AA,
    0xD62F_105D,
    0x0244_1453,
    0xD8A1_E681,
    0xE7D3_FBC8,
    0x21E1_CDE6,
    0xC337_07D6,
    0xF4D5_0D87,
    0x455A_14ED,
    0xA9E3_E905,
    0xFCEF_A3F8,
    0x676F_02D9,
    0x8D2A_4C8A,
    0xFFFA_3942,
    0x8771_F681,
    0x6D9D_6122,
    0xFDE5_380C,
    0xA4BE_EA44,
    0x4BDE_CFA9,
    0xF6BB_4B60,
    0xBEBF_BC70,
    0x289B_7EC6,
    0xEAA1_27FA,
    0xD4EF_3085,
    0x0488_1D05,
    0xD9D4_D039,
    0xE6DB_99E5,
    0x1FA2_7CF8,
    0xC4AC_5665,
    0xF429_2244,
    0x432A_FF97,
    0xAB94_23A7,
    0xFC93_A039,
    0x655B_59C3,
    0x8F0C_CC92,
    0xFFEF_F47D,
    0x8584_5DD1,
    0x6FA8_7E4F,
    0xFE2C_E6E0,
    0xA301_4314,
    0x4E08_11A1,
    0xF753_7E82,
    0xBD3A_F235,
    0x2AD7_D2BB,
    0xEB86_D391,
];

/// RC4: the same operation hides the data and shows it again.
#[derive(Clone, Debug)]
pub struct Rc4 {
    bytes: [u8; 256],
    first: u8,
    second: u8,
}

impl Rc4 {
    /// Without a key, nothing.
    pub fn new(key: &[u8]) -> Option<Self> {
        let mut bytes = [0; 256];
        for (value, byte) in (0..=u8::MAX).zip(&mut bytes) {
            *byte = value;
        }
        if key.is_empty() {
            return None;
        }
        let mut other = 0_u8;
        for (at, key) in (0..256).zip(key.iter().cycle()) {
            other = other.wrapping_add(bytes[at]).wrapping_add(*key);
            bytes.swap(at, other.into());
        }
        Some(Self { bytes, first: 0, second: 0 })
    }

    /// Goes on from where the last data ended.
    pub fn apply(&mut self, data: &mut [u8]) {
        for byte in data {
            self.first = self.first.wrapping_add(1);
            let one = self.bytes[usize::from(self.first)];
            self.second = self.second.wrapping_add(one);
            let other = self.bytes[usize::from(self.second)];
            self.bytes.swap(self.first.into(), self.second.into());
            *byte ^= self.bytes[usize::from(one.wrapping_add(other))];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn sums_are_the_ones_of_the_standard() {
        let digits = "1234567890".repeat(8);
        for (text, sum) in [
            ("", "d41d8cd98f00b204e9800998ecf8427e"),
            ("abc", "900150983cd24fb0d6963f7d28e17f72"),
            ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
            (&digits, "57edf4a22be3c955ac49da2e2107b67a"),
        ] {
            assert_eq!(write(&md5(text.as_bytes())), sum, "{text}");
        }
        // Around the size where the length needs one more block.
        let sums: Vec<_> = (54..=65).map(|size| md5(&vec![b'a'; size])).collect();
        assert!((1..sums.len()).all(|at| !sums[..at].contains(&sums[at])));
    }

    #[test]
    fn data_is_hidden_and_shown_again() {
        for (key, text, hidden) in [
            ("Key", "Plaintext", "bbf316e8d940af0ad3"),
            ("Wiki", "pedia", "1021bf0420"),
            ("Secret", "Attack at dawn", "45a01f645fc35b383552544b9bf5"),
        ] {
            let mut data = text.as_bytes().to_vec();
            let mut key = Rc4::new(key.as_bytes()).unwrap();
            let mut again = key.clone();
            let (start, end) = data.split_at_mut(3);
            key.apply(start);
            key.apply(end);
            assert_eq!(write(&data), hidden);
            again.apply(&mut data);
            assert_eq!(data, text.as_bytes());
        }
        assert!(Rc4::new(&[]).is_none());
    }
}
