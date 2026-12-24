//! Games that read how far the mouse goes put it back in the same place again and again. In a window, the pointer of
//! the screen then stays free, so that it can leave the game and reach the menu, and the game sees it moved by as much.
//! A game that only sometimes takes the mouse to a place, such as the person whose turn it is, moves the pointer.

/// How many times in a row the game must put the mouse in the same place.
const TIMES: u32 = 3;

/// The longest time between two of them, in milliseconds. After it, the game has stopped doing so.
const PAUSE: u32 = 500;

#[derive(Debug, Default)]
pub struct Holder {
    /// Where the game put it last time, and how many times in a row.
    last: Option<(i32, i32)>,
    times: u32,
    /// When it did, in milliseconds.
    when: u32,
    /// Where the pointer of the screen is, in the picture of the game.
    real: Option<(i32, i32)>,
    /// What the game sees is that far from the pointer of the screen.
    offset: (i32, i32),
}

impl Holder {
    /// The game put the mouse somewhere. Returns whether the pointer of the screen must go there too.
    pub fn game_moved(&mut self, to: (i32, i32), is_full: bool, now: u32) -> bool {
        if self.last == Some(to) && !self.has_stopped(now) {
            self.times = self.times.saturating_add(1);
        } else {
            (self.last, self.times) = (Some(to), 1);
        }
        self.when = now;
        let Some(real) = self.real.filter(|_| self.times >= TIMES && !is_full) else {
            self.offset = (0, 0);
            return true;
        };
        self.offset = (to.0 - real.0, to.1 - real.1);
        false
    }

    fn has_stopped(&self, now: u32) -> bool {
        now.wrapping_sub(self.when) > PAUSE
    }

    /// The pointer of the screen moved: where the game sees it, inside a picture of this size.
    pub fn seen(&mut self, real: (i32, i32), size: (u32, u32), now: u32) -> (i32, i32) {
        if self.has_stopped(now) {
            self.offset = (0, 0);
        }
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
        assert_eq!(holder.seen((300, 200), SIZE, 0), (300, 200));
        // The first times, the pointer goes there.
        assert!(holder.game_moved((160, 100), false, 0) && holder.game_moved((160, 100), false, 0));
        assert_eq!(holder.seen((160, 100), SIZE, 0), (160, 100));
        assert_eq!(holder.seen((170, 90), SIZE, 0), (170, 90));
        // Then it stays, and the game sees it from where it put it.
        assert!(!holder.game_moved((160, 100), false, 0));
        assert_eq!(holder.seen((175, 80), SIZE, 0), (165, 90));
        assert!(!holder.game_moved((160, 100), false, 0));
        assert_eq!(holder.seen((175, 0), SIZE, 0), (160, 20));
        assert_eq!(holder.seen((0, 0), SIZE, 0), (0, 20));
        // Another place, or the full screen, moves the pointer again.
        assert!(holder.game_moved((10, 10), false, 0));
        assert_eq!(holder.seen((10, 10), SIZE, 0), (10, 10));
        let mut full = Holder::default();
        full.seen((1, 1), SIZE, 0);
        assert!((0..5).all(|_| full.game_moved((160, 100), true, 0)));
    }

    #[test]
    fn mouse_put_in_a_place_now_and_then_is_not_held() {
        let mut holder = Holder::default();
        holder.seen((34, 479), SIZE, 0);
        // At each turn, some seconds after the last one, the pointer goes there.
        assert!((1..9).all(|turn| holder.game_moved((312, 300), false, turn * 3000)));
        assert_eq!(holder.seen((500, 20), SIZE, 24_001), (500, 20));
        // A game that held it and stopped sees the pointer where it is.
        assert!(!(0..5).all(|frame| holder.game_moved((160, 100), false, 30_000 + frame * 16)));
        assert_ne!(holder.seen((34, 479), SIZE, 30_100), (34, 479));
        assert_eq!(holder.seen((34, 479), SIZE, 31_000), (34, 479));
    }

    #[test]
    fn without_a_pointer_the_game_moves_it() {
        let mut holder = Holder::default();
        assert!((0..5).all(|_| holder.game_moved((160, 100), false, 0)));
    }
}
