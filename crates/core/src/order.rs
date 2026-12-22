//! Sorting with a comparison that belongs to the game, which may contradict itself. The sort of Rust may panic then.

/// The order in which `count` elements must be, by their positions. Equal ones stay as they were.
/// `is_after` says whether the first element must come after the second one.
pub fn sorted(count: usize, mut is_after: impl FnMut(usize, usize) -> bool) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    let mut size = 1;
    // Joins neighbors that are already in order: pairs, then groups of four, and so on.
    while size < count {
        let mut joined = Vec::with_capacity(count);
        for group in order.chunks(size * 2) {
            let (mut left, mut right) = group.split_at(size.min(group.len()));
            while let ([first, left_rest @ ..], [second, right_rest @ ..]) = (left, right) {
                if is_after(*first, *second) {
                    joined.push(*second);
                    right = right_rest;
                } else {
                    joined.push(*first);
                    left = left_rest;
                }
            }
            joined.extend(left);
            joined.extend(right);
        }
        order = joined;
        size *= 2;
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::for_each_seed;

    #[test]
    fn order_is_the_one_of_a_stable_sort() {
        for_each_seed(2_000, |random| {
            let values: Vec<u8> = (0..random.below(70)).map(|_| random.byte() % 16).collect();
            let mut expected: Vec<usize> = (0..values.len()).collect();
            expected.sort_by_key(|&index| values[index]);
            assert_eq!(sorted(values.len(), |a, b| values[a] > values[b]), expected);
        });
    }

    #[test]
    fn absurd_comparison_still_gives_every_element_once() {
        for_each_seed(500, |random| {
            let count = random.below(70) as usize;
            let mut order = sorted(count, |_, _| random.byte() < 128);
            order.sort_unstable();
            assert_eq!(order, (0..count).collect::<Vec<_>>());
        });
    }
}
