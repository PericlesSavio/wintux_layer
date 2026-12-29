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

    /// The game keeps the mouse in a place, away from the pointer of the screen.
    #[must_use]
    pub fn is_holding(&self, now: u32) -> bool {
        self.times >= TIMES && !self.has_stopped(now)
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

/// Games that use DirectInput only hear how far the mouse goes, and move a cursor of their own, which stops at the edges
/// of the screen. The pointer of the user is not where that cursor is: each one starts in its place, and a game may
/// put its cursor somewhere else when a level starts. In Windows nobody sees the other pointer, and the mouse has no end;
/// here it stops at the edge of the window, and part of the screen of the game would be out of reach.
///
/// So that both are in the same place, the mouse seems to go very far, which leaves the cursor of the game at an edge, and
/// then comes back from there to where the pointer is. When the pointer gets to an edge, half of this is enough.
#[derive(Debug, Default)]
pub struct Follower {
    axes: [Axis; 2],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Axis {
    /// The game hears about every movement.
    #[default]
    Follows,
    /// The cursor of the game may be anywhere, until the mouse moves.
    Lost,
    /// The game will hear that the mouse went very far, to this edge.
    Goes { edge: i32 },
    /// It heard that, at this time.
    Arrived { edge: i32, when: u32 },
}

/// Farther than any screen of the time.
const FAR: i32 = 4096;

/// How long the cursor stays at the edge, in milliseconds. A game that reads all the movements until there are no more
/// would add the way there to the way back.
const STAY: u32 = 20;

impl Follower {
    /// The cursor of the game may be anywhere. When the mouse moves, it goes to the first position, and comes back.
    pub fn align(&mut self) {
        self.axes = [Axis::Lost; 2];
    }

    /// The pointer moved. `edges` are the first and the last position on each axis, when they are known; while the user
    /// drags something, the cursor is not taken to them. Returns how far the mouse goes on each axis.
    pub fn moved(&mut self, from: (i32, i32), to: (i32, i32), edges: Option<[(i32, i32); 2]>) -> [i32; 2] {
        let ways = [(from.0, to.0), (from.1, to.1)];
        if self.axes.contains(&Axis::Lost) {
            self.axes = [0, 1].map(|index| Axis::Goes { edge: edges.map_or(0, |edges| edges[index].0) });
            return [-FAR; 2];
        }
        std::array::from_fn(|index| {
            let (from, to) = ways[index];
            if self.axes[index] != Axis::Follows || from == to {
                return 0;
            }
            match edges.map(|edges| edges[index]) {
                Some((first, _)) if to <= first => {
                    self.axes[index] = Axis::Goes { edge: to };
                    -FAR
                }
                Some((_, last)) if to >= last => {
                    self.axes[index] = Axis::Goes { edge: to };
                    FAR
                }
                _ => to - from,
            }
        })
    }

    /// The game heard about every movement until now.
    pub fn heard(&mut self, now: u32) {
        for axis in &mut self.axes {
            if let Axis::Goes { edge } = *axis {
                *axis = Axis::Arrived { edge, when: now };
            }
        }
    }

    /// How far the mouse goes on each axis to come back from the edges, when it is time.
    pub fn come_back(&mut self, pointer: (i32, i32), now: u32) -> [i32; 2] {
        let pointer = [pointer.0, pointer.1];
        std::array::from_fn(|index| match self.axes[index] {
            Axis::Arrived { edge, when } if now.wrapping_sub(when) >= STAY => {
                self.axes[index] = Axis::Follows;
                pointer[index] - edge
            }
            _ => 0,
        })
    }
}

/// `NightStone` takes its cursor one and a half times farther than the mouse went, and faster at each time that it finds the
/// mouse moving, up to twice that. In Windows nobody sees the other pointer, but here both should be in the same place: the
/// mouse seems to go less, by the same rule.
#[derive(Debug)]
pub struct FastCursor {
    /// How much faster each axis is now.
    speeds: [f32; 2],
}

impl Default for FastCursor {
    fn default() -> Self {
        Self { speeds: [1.0; 2] }
    }
}

impl FastCursor {
    /// Where the cursor goes when the game hears that the mouse went this far. It drops the fraction.
    #[expect(clippy::cast_possible_truncation, reason = "the game does it, and the distances are small")]
    fn points(distance: i32, speed: f32) -> i32 {
        (f64::from(distance) * f64::from(speed) * 1.5) as i32
    }

    /// How far the mouse has to go on each axis for the cursor to move as much as in `motion`, where what is left stays
    /// for the next time. The game must hear about it, because its speed changes.
    pub fn slow_down(&mut self, motion: &mut [i32; 2]) -> [i32; 2] {
        const MOST: f32 = 2.0;
        std::array::from_fn(|index| {
            let (speed, left) = (&mut self.speeds[index], &mut motion[index]);
            let wanted = left.abs();
            // It never goes farther than the cursor. One more point of the mouse would be too much.
            let (mut least, mut most) = (0, wanted);
            while least < most {
                let middle = (least + most + 1) / 2;
                if Self::points(middle, *speed) <= wanted { least = middle } else { most = middle - 1 }
            }
            let distance = least * left.signum();
            if distance == 0 {
                *speed = 1.0;
            }
            *left -= Self::points(distance, *speed);
            *speed = (*speed + 0.01).min(MOST);
            distance
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a game does with the movements that it hears.
    fn follow(cursor: &mut [i32; 2], gone: [i32; 2]) {
        for (index, last) in [639, 479].into_iter().enumerate() {
            cursor[index] = (cursor[index] + gone[index]).clamp(0, last);
        }
    }

    const EDGES: Option<[(i32, i32); 2]> = Some([(0, 639), (0, 479)]);

    #[test]
    fn cursor_of_the_game_goes_to_the_pointer() {
        let (mut follower, mut cursor) = (Follower::default(), [320, 240]);
        follower.align();
        assert_eq!(follower.come_back((500, 70), 900), [0, 0]);
        follow(&mut cursor, follower.moved((490, 70), (500, 70), EDGES));
        assert_eq!(cursor, [0, 0]);
        // What the mouse does meanwhile counts at the end.
        assert_eq!(follower.moved((500, 70), (510, 60), EDGES), [0, 0]);
        assert_eq!(follower.come_back((510, 60), 1000), [0, 0]);
        follower.heard(1000);
        assert_eq!(follower.come_back((510, 60), 1019), [0, 0]);
        follow(&mut cursor, follower.come_back((510, 60), 1020));
        assert_eq!(cursor, [510, 60]);
        follow(&mut cursor, follower.moved((510, 60), (400, 70), EDGES));
        assert_eq!((cursor, follower.come_back((400, 70), 2000)), ([400, 70], [0, 0]));
    }

    #[test]
    fn edges_put_the_cursor_of_the_game_in_its_place() {
        // The game put its cursor somewhere else.
        let (mut follower, mut cursor) = (Follower::default(), [100, 100]);
        follow(&mut cursor, follower.moved((300, 200), (639, 210), EDGES));
        assert_eq!(cursor, [639, 110]);
        follower.heard(0);
        // The other axis goes on.
        follow(&mut cursor, follower.moved((639, 210), (600, 220), EDGES));
        assert_eq!(cursor, [639, 120]);
        follow(&mut cursor, follower.come_back((600, 220), 20));
        assert_eq!(cursor, [600, 120]);
        // Without edges, they are movements like any other.
        assert_eq!(follower.moved((600, 220), (639, 0), None), [39, -220]);
    }

    #[test]
    fn fast_cursor_stays_with_the_pointer() {
        for steps in [&[1][..], &[7, 0, -3], &[-40, 25], &[12; 200], &[2, 2, 0, 0]] {
            let (mut fast, mut left) = (FastCursor::default(), [0; 2]);
            let (mut pointer, mut cursor, mut speed) = (0, 0, 1.0_f32);
            for step in steps.iter().cycle().take(400) {
                pointer += step;
                left[0] += step;
                let [distance, other] = fast.slow_down(&mut left);
                // What the game does.
                if distance == 0 {
                    speed = 1.0;
                }
                cursor += FastCursor::points(distance, speed);
                speed = (speed + 0.01).min(2.0);
                assert!((pointer - cursor).abs() <= 2 && other == 0, "{steps:?}: {cursor}, not {pointer}");
            }
        }
    }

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
