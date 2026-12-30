//! The bits of a frame, from the lowest one of each byte, and its codes.

use super::Damaged;

/// The longest code.
const LONGEST: u32 = 13;

#[derive(Clone)]
pub struct Bits<'a> {
    data: &'a [u8],
    /// The next bit.
    pub at: usize,
}

impl<'a> Bits<'a> {
    pub const fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    pub const fn left(&self) -> usize {
        (self.data.len() * 8).saturating_sub(self.at)
    }

    /// The next bits, up to 24, without passing them. After the end they are zero.
    pub fn peek(&self, count: u32) -> u32 {
        let start = self.at / 8;
        let bytes = match self.data.get(start..start + 4) {
            Some(&[a, b, c, d]) => [a, b, c, d],
            _ => std::array::from_fn(|index| self.data.get(start + index).copied().unwrap_or(0)),
        };
        u32::from_le_bytes(bytes) >> (self.at % 8) & ((1 << count) - 1)
    }

    pub fn skip(&mut self, count: usize) -> Result<(), Damaged> {
        if count > self.left() {
            return Err(Damaged);
        }
        self.at += count;
        Ok(())
    }

    pub fn number(&mut self, count: u32) -> Result<u32, Damaged> {
        let number = self.peek(count);
        self.skip(count as usize)?;
        Ok(number)
    }

    pub fn is_set(&mut self) -> Result<bool, Damaged> {
        Ok(self.number(1)? != 0)
    }

    /// Goes to the start of a byte.
    pub const fn align(&mut self) {
        self.at = self.at.next_multiple_of(8);
    }

    /// What starts in this byte.
    pub fn rest(&self) -> &'a [u8] {
        self.data.get(self.at / 8..).unwrap_or_default()
    }

    pub fn code(&mut self, book: &Book) -> Result<u8, Damaged> {
        let (value, size) = book.0[self.peek(LONGEST) as usize];
        if size == 0 {
            return Err(Damaged);
        }
        self.skip(size.into())?;
        Ok(value)
    }

    /// A number with its sign, which is in the lowest bit of the code.
    pub fn signed(&mut self, book: &Book) -> Result<i32, Damaged> {
        self.code(book).map(|code| signed(code.into()))
    }
}

/// 0, 1, -1, 2, -2 and so on.
pub const fn signed(code: i32) -> i32 {
    if code % 2 == 0 { -(code / 2) } else { code / 2 + 1 }
}

/// The value of each code and its size, by the next bits.
#[derive(Debug)]
pub struct Book(Vec<(u8, u8)>);

impl Book {
    /// The codes of each row start with one more set bit than the ones of the row before, and then have as many bits as
    /// the row says.
    pub fn new(rows: &[u8]) -> Result<Self, Damaged> {
        let mut book = vec![(0, 0); 1 << LONGEST];
        let mut values = 0..=u8::MAX;
        for (row, &bits) in (0_u32..).zip(rows) {
            // The last one needs no clear bit to end its start.
            let end = u32::from(row as usize + 1 != rows.len());
            let size = row + end + u32::from(bits);
            let start = ((1_u32 << row) - 1) << (u32::from(bits) + end);
            for (code, value) in (0..1_u32 << bits).zip(&mut values) {
                if size > LONGEST {
                    return Err(Damaged);
                }
                // A book of a single code still takes a bit.
                let size = size.max(1);
                let first = (start | code).reverse_bits() >> (32 - size);
                for place in (first as usize..book.len()).step_by(1 << size) {
                    book[place] = (value, u8::try_from(size).map_err(|_| Damaged)?);
                }
            }
        }
        Ok(Self(book))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_have_as_many_bits_as_their_row() {
        // 0, 10x and 11xx, from the lowest bit.
        let book = Book::new(&[0, 1, 2]).expect("a book");
        let mut bits = Bits::new(&[0b0011_1010, 0b0000_1111]);
        let codes = std::iter::from_fn(|| bits.code(&book).ok()).take(4).collect::<Vec<u8>>();
        assert_eq!(codes, [0, 2, 3, 6]);
        assert!(Book::new(&[4; 14]).is_err());
        assert!(Bits::new(&[]).code(&book).is_err());
    }

    #[test]
    fn signs_are_in_the_lowest_bit() {
        assert_eq!([0, 1, 2, 3, 4].map(signed), [0, 1, -1, 2, -2]);
        let mut bits = Bits::new(&[0b1010_0110, 1, 2, 3, 4]);
        assert_eq!((bits.number(3), bits.is_set(), bits.left()), (Ok(6), Ok(false), 36));
        bits.align();
        assert_eq!((bits.rest(), bits.number(24)), (&[1, 2, 3, 4][..], Ok(0x03_0201)));
        assert!(bits.skip(9).is_err());
    }
}
