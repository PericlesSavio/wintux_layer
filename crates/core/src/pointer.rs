//! Games that read how far the mouse goes put it back in the same place again and again. In a window, the pointer of
//! the screen then stays free, so that it can leave the game and reach the menu, and the game sees it moved by as much.

/// How many times in a row the game must put the mouse in the same place.
const TIMES: u32 = 3;

#[derive(Debug, Default)]
pub struct Holder {
    /// Where the game put it last time, and how many times in a row.
    last: Option<(i32, i32)>,
    times: u32,
    /// Where the pointer of the screen is, in the picture of the game.
    real: Option<(i32, i32)>,
    /// What the game sees is that far from the pointer of the screen.
    offset: (i32, i32),
}

impl Holder {
    /// The game put the mouse somewhere. Returns whether the pointer of the screen must go there too.
    pub fn game_moved(&mut self, to: (i32, i32), is_full: bool) -> bool {
        if self.last == Some(to) {
            self.times = self.times.saturating_add(1);
        } else {
            (self.last, self.times) = (Some(to), 1);
        }
        let Some(real) = self.real.filter(|_| self.times >= TIMES && !is_full) else {
            self.offset = (0, 0);
            return true;
        };
        self.offset = (to.0 - real.0, to.1 - real.1);
        false
    }

    /// The pointer of the screen moved: where the game sees it, inside a picture of this size.
    pub fn seen(&mut self, real: (i32, i32), size: (u32, u32)) -> (i32, i32) {
        self.real = Some(real);
        let limit =
            |value: i32, size: u32| value.clamp(0, i32::try_from(size).unwrap_or(i32::MAX).saturating_sub(1).max(0));
        (limit(real.0 + self.offset.0, size.0), limit(real.1 + self.offset.1, size.1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (640, 480);

    #[test]
    fn mouse_put_back_again_and_again_stays_free_in_a_window() {
        let mut holder = Holder::default();
        assert_eq!(holder.seen((300, 200), SIZE), (300, 200));
        // The first times, the pointer goes there.
        assert!(holder.game_moved((160, 100), false) && holder.game_moved((160, 100), false));
        assert_eq!(holder.seen((160, 100), SIZE), (160, 100));
        assert_eq!(holder.seen((170, 90), SIZE), (170, 90));
        // Then it stays, and the game sees it from where it put it.
        assert!(!holder.game_moved((160, 100), false));
        assert_eq!(holder.seen((175, 80), SIZE), (165, 90));
        assert!(!holder.game_moved((160, 100), false));
        assert_eq!(holder.seen((175, 0), SIZE), (160, 20));
        assert_eq!(holder.seen((0, 0), SIZE), (0, 20));
        // Another place, or the full screen, moves the pointer again.
        assert!(holder.game_moved((10, 10), false));
        assert_eq!(holder.seen((10, 10), SIZE), (10, 10));
        let mut full = Holder::default();
        full.seen((1, 1), SIZE);
        assert!((0..5).all(|_| full.game_moved((160, 100), true)));
    }

    #[test]
    fn without_a_pointer_the_game_moves_it() {
        let mut holder = Holder::default();
        assert!((0..5).all(|_| holder.game_moved((160, 100), false)));
    }
}
