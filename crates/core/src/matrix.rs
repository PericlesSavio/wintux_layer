//! The matrices of Direct3D: four rows of four numbers, which move a point written as a row.

pub type Matrix = [f32; 16];

pub const IDENTITY: Matrix = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// `first` and then `second`: a point moved by the result is moved by `first`, then by `second`.
#[must_use]
pub fn multiply(first: &Matrix, second: &Matrix) -> Matrix {
    std::array::from_fn(|at| {
        let (row, column) = (at / 4, at % 4);
        (0..4).map(|step| first[row * 4 + step] * second[step * 4 + column]).sum()
    })
}

/// Turns a direction as the matrix says, without moving it.
#[must_use]
pub fn turned(direction: [f32; 3], matrix: &Matrix) -> [f32; 3] {
    std::array::from_fn(|column| (0..3).map(|row| direction[row] * matrix[row * 4 + column]).sum())
}

/// Where the matrix puts a point.
#[must_use]
pub fn moved(point: [f32; 3], matrix: &Matrix) -> [f32; 3] {
    let turned = turned(point, matrix);
    std::array::from_fn(|column| turned[column] + matrix[12 + column])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_then_growing_is_not_growing_then_moving() {
        let mut moving = IDENTITY;
        moving[12] = 5.0;
        let mut growing = IDENTITY;
        growing[0] = 2.0;
        assert_eq!(multiply(&moving, &IDENTITY), moving);
        // A point at zero goes to 5, and then to 10; or stays at zero, and then goes to 5.
        assert_eq!(multiply(&moving, &growing)[12], 10.0);
        assert_eq!(multiply(&growing, &moving)[12], 5.0);
        assert_eq!(multiply(&growing, &moving)[0], 2.0);
    }
}
