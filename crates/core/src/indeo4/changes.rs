//! From the numbers of a block to its points: the Haar and the slant transforms, in one direction or in both.

/// The points of a block, or its numbers, in rows. A block of 4 by 4 has only the first 16.
pub type Block = [i32; 64];

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Haar,
    Slant,
    /// The numbers are the points.
    Plain,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Way {
    Both,
    Rows,
    Columns,
}

#[derive(Clone, Copy)]
pub struct Transform {
    pub kind: Kind,
    pub way: Way,
    /// The points of a side: 4 or 8.
    pub size: usize,
}

impl Transform {
    /// By its number in the file. The missing ones are of cosines, which no decoder is known to have.
    pub const fn from_number(number: u32) -> Option<Self> {
        use {Kind::*, Way::*};
        let (kind, way) = match number {
            0 | 10 => (Haar, Both),
            1 | 13 => (Haar, Rows),
            2 | 14 => (Haar, Columns),
            3 => (Plain, Both),
            4 | 11 => (Slant, Both),
            5 | 15 => (Slant, Rows),
            6 | 16 => (Slant, Columns),
            _ => return None,
        };
        Some(Self { kind, way, size: if number < 10 { 8 } else { 4 } })
    }

    /// Whether the first number of a block is only the change from the one of the block before.
    pub fn follows_last(self) -> bool {
        self.way == Way::Both || self.kind == Kind::Slant && self.size == 8
    }

    /// The points of a block that only has its first number.
    pub fn flat(self, first: i32) -> Block {
        let mut points = [0; 64];
        let (value, columns, rows) = match (self.kind, self.way) {
            (Kind::Haar, _) => (first >> 3, self.size, self.size),
            (Kind::Plain, _) => (first, 1, 1),
            (Kind::Slant, Way::Both) => ((first + 1) >> 1, self.size, self.size),
            (Kind::Slant, Way::Rows) => ((first + 1) >> 1, self.size, 1),
            (Kind::Slant, Way::Columns) => ((first + 1) >> 1, 1, self.size),
        };
        for row in points.chunks_mut(self.size).take(rows) {
            row[..columns].fill(value);
        }
        points
    }

    pub fn points(self, mut block: Block) -> Block {
        if self.kind == Kind::Plain {
            return block;
        }
        let size = self.size;
        if self.kind == Kind::Haar && self.way == Way::Both {
            // The numbers of the first corner have one bit less.
            for row in block.chunks_mut(size).take(size / 2) {
                row[..size / 2].iter_mut().for_each(|number| *number *= 2);
            }
        }
        if self.way != Way::Rows {
            for column in 0..size {
                self.line(&mut block, column, size, self.way == Way::Columns);
            }
        }
        if self.way != Way::Columns {
            for row in 0..size {
                self.line(&mut block, row * size, 1, true);
            }
        }
        block
    }

    /// Changes a row or a column, whose numbers are so far from each other.
    fn line(self, block: &mut Block, start: usize, step: usize, is_last: bool) {
        if self.size == 8 {
            let line: [i32; 8] = std::array::from_fn(|index| block[start + index * step]);
            if line != [0; 8] {
                let line = if self.kind == Kind::Haar { haar_8(line) } else { slant_8(line) };
                self.put(&line, block, start, step, is_last);
            }
        } else {
            let line: [i32; 4] = std::array::from_fn(|index| block[start + index * step]);
            if line != [0; 4] {
                let line = if self.kind == Kind::Haar { haar_4(line) } else { slant_4(line) };
                self.put(&line, block, start, step, is_last);
            }
        }
    }

    fn put(self, line: &[i32], block: &mut Block, start: usize, step: usize, is_last: bool) {
        // The slant has one bit more until its end.
        let is_halved = is_last && self.kind == Kind::Slant;
        for (index, &value) in line.iter().enumerate() {
            block[start + index * step] = if is_halved { (value + 1) >> 1 } else { value };
        }
    }
}

const fn halves(a: i32, b: i32) -> (i32, i32) {
    ((a + b) >> 1, (a - b) >> 1)
}

fn haar_8([a, b, c, d, e, f, g, h]: [i32; 8]) -> [i32; 8] {
    let (left, right) = halves(a * 2, b * 2);
    let ((first, second), (third, fourth)) = (halves(left, c), halves(right, d));
    let pairs = [halves(first, e), halves(second, f), halves(third, g), halves(fourth, h)];
    let [(a, b), (c, d), (e, f), (g, h)] = pairs;
    [a, b, c, d, e, f, g, h]
}

fn haar_4([a, b, c, d]: [i32; 4]) -> [i32; 4] {
    let (left, right) = halves(a, b);
    let ((a, b), (c, d)) = (halves(left, c), halves(right, d));
    [a, b, c, d]
}

const fn both(a: i32, b: i32) -> (i32, i32) {
    (a + b, a - b)
}

/// A turn by 1/2 and 5/4.
const fn turn(a: i32, b: i32) -> (i32, i32) {
    (((a + b * 2 + 2) >> 2) + a, ((a * 2 - b + 2) >> 2) - b)
}

fn slant_8([a, b, c, d, e, f, g, h]: [i32; 8]) -> [i32; 8] {
    // A turn by 1/2 and 7/8.
    let (fourth, fifth) = (d + ((b * 4 - d + 4) >> 3), b + ((-b - d * 4 + 4) >> 3));
    let (first, fifth) = both(a, fifth);
    let (second, sixth) = both(e, f);
    let (seventh, third) = both(h, g);
    let (fourth, eighth) = both(fourth, c);
    let (first, second) = both(first, second);
    let (fourth, third) = turn(fourth, third);
    let (fifth, sixth) = both(fifth, sixth);
    let (eighth, seventh) = turn(eighth, seventh);
    let ((a, d), (b, c)) = (both(first, fourth), both(second, third));
    let ((e, h), (f, g)) = (both(fifth, eighth), both(sixth, seventh));
    [a, b, c, d, e, f, g, h]
}

fn slant_4([a, b, c, d]: [i32; 4]) -> [i32; 4] {
    let ((first, second), (fourth, third)) = (both(a, c), turn(b, d));
    let ((a, d), (b, c)) = (both(first, fourth), both(second, third));
    [a, b, c, d]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_number_alone_gives_a_flat_block() {
        for number in [0, 3, 4, 5, 6, 10, 11, 15, 16] {
            let transform = Transform::from_number(number).expect("a known one");
            let mut block = [0; 64];
            block[0] = 80;
            assert_eq!(transform.points(block), transform.flat(80), "{number}");
        }
        assert!([7, 12, 17, 18].iter().all(|&number| Transform::from_number(number).is_none()));
    }

    #[test]
    fn second_number_divides_the_block() {
        let block = |place: usize| {
            let mut block = [0; 64];
            (block[0], block[place]) = (80, 40);
            block
        };
        let row = |number, at| Transform::from_number(number).expect("a known one").points(block(1))[..at].to_vec();
        assert_eq!(row(0, 8), [15, 15, 15, 15, 5, 5, 5, 5]);
        assert_eq!(row(10, 4), [15, 15, 5, 5]);
        assert_eq!(row(4, 8), [70, 63, 53, 45, 35, 28, 18, 10]);
        assert_eq!(row(11, 4), [65, 50, 30, 15]);
        let columns = Transform::from_number(16).expect("a known one").points(block(4));
        assert_eq!(columns.iter().step_by(4).take(4).copied().collect::<Vec<i32>>(), [65, 50, 30, 15]);
    }
}
