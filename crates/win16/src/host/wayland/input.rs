//! The pointer and the keyboard, which become the lines of `gui/user/input.rs`.

use super::*;

impl Host {
    // ---- pointer ----

    /// Hands a window that is being dragged by its title bar to the window manager, once the pointer moves.
    pub(super) fn start_move(&mut self) -> std::io::Result<()> {
        const STILL: i32 = 3;
        if self.moving.is_some() {
            return Ok(());
        }
        if let Some((serial, from)) = self.pointer.pressed
            && (self.pointer.at.0 - from.0).abs().max((self.pointer.at.1 - from.1).abs()) >= STILL
            && let Some(id) = user::dragged()
            && let Some(w) = self.wins.get(&id)
        {
            // the pointer already left the point where it took the window
            let to = (w.at.0 + self.pointer.at.0 - from.0, w.at.1 + self.pointer.at.1 - from.1);
            let ids = w.ids;
            self.c.req(ids.place, 2, &[int(to.0), int(to.1)])?;
            self.c.req(ids.surface, 6, &[])?;
            self.c.req(ids.role, 5, &[N(self.g.seat), N(serial)])?;
            self.moving = Some(id);
            if tracing() {
                eprintln!("[wayland] window {id} moves with the window manager");
            }
        }
        Ok(())
    }

    /// Windows that are not where the program put them: the user moved them.
    pub(super) fn places(&mut self, lines: &mut Vec<String>) {
        let (scale, origin) = (self.scale, self.origin);
        let mut list = None;
        for (id, w) in &mut self.wins {
            if w.moved && w.mapped && !w.shown.is_menu && w.changed.elapsed() >= SETTLE {
                w.moved = false;
                let (x, y) = (scale.down(w.at.0 - origin.0), scale.down(w.at.1 - origin.1));
                if (x, y) != (w.shown.x, w.shown.y) {
                    let known = list.get_or_insert_with(user::surfaces).iter().find(|f| f.id == *id);
                    w.outdated = known.map(|f| (f.x, f.y)).filter(|at| *at != (x, y));
                    lines.push(format!("place {id} {x} {y} {} {}", w.shown.w, w.shown.h));
                    (w.shown.x, w.shown.y) = (x, y);
                }
            }
        }
    }

    /// Ends a move made by the window manager, which had the mouse and kept the release of the button: the program is
    /// told of the new position first.
    pub(super) fn land(&mut self, at_once: bool, lines: &mut Vec<String>) {
        const LONGEST: Duration = Duration::from_millis(100);
        let Some(id) = self.moving else { return };
        let is_known = self.wins.get(&id).is_none_or(|w| w.moved);
        if !at_once && !self.landing.is_some_and(|t| is_known || t.elapsed() >= LONGEST) {
            return;
        }
        (self.moving, self.landing) = (None, None);
        self.places(lines);
        if self.pointer.pressed.take().is_some() {
            lines.push("u 0".into());
        }
        let (x, y) = self.pointer.at;
        self.pointer_moved(x * 256, y * 256, lines);
    }

    fn pointer_moved(&mut self, x: i32, y: i32, lines: &mut Vec<String>) {
        // positions come in 1/256 of a pixel, from the corner of the window
        self.pointer.at = (x.div_euclid(256), y.div_euclid(256));
        let Some(w) = self.wins.get(&self.pointer.over).filter(|_| self.moving.is_none()) else { return };
        let (x, y) = self.to_program(w.at.0 + self.pointer.at.0, w.at.1 + self.pointer.at.1);
        if lines.last().is_some_and(|p| p.starts_with("m ")) {
            lines.pop();
        }
        lines.push(format!("m {x} {y}"));
    }

    pub(super) fn pointer_event(&mut self, opcode: u32, b: &[u8], lines: &mut Vec<String>) {
        match opcode {
            0 => {
                // enter
                let surface = u32le(b, 4);
                let id = self.wins.iter().find(|(_, w)| w.ids.surface == surface).map_or(0, |(&id, _)| id);
                self.pointer.over = id;
                self.pointer.entered = u32le(b, 0);
                self.pointer.cursor = None;
                if self.moving.is_some() {
                    self.landing = Some(Instant::now());
                }
                let is_menu = self.wins.get(&id).is_some_and(|w| w.shown.is_menu);
                lines.push(format!("over {}", if is_menu { 1 } else { id }));
                self.pointer_moved(i32le(b, 8), i32le(b, 12), lines);
            }
            1 => {
                self.pointer.over = 0;
                lines.push("over 0".into());
            }
            2 => self.pointer_moved(i32le(b, 4), i32le(b, 8), lines),
            3 => {
                let button = match u32le(b, 8) {
                    0x110 => 0,
                    0x111 => 2,
                    0x112 => 1,
                    _ => return,
                };
                let is_down = u32le(b, 12) == 1;
                if self.moving.is_some() {
                    self.land(true, lines);
                    if button == 0 && !is_down {
                        return; // already told
                    }
                }
                if button == 0 {
                    self.pointer.pressed = is_down.then_some((u32le(b, 0), self.pointer.at));
                }
                lines.push(format!("{} {button}", if is_down { "d" } else { "u" }));
            }
            4 if u32le(b, 4) == 0 => {
                // a step of the wheel is some 15 pixels, and a touchpad tells less at a time
                const STEP: i32 = 12 * 256;
                self.pointer.wheel += i32le(b, 8);
                if self.pointer.wheel.abs() >= STEP {
                    lines.push(format!("wheel {}", (self.pointer.wheel > 0) as u8));
                    self.pointer.wheel = 0;
                }
            }
            _ => {}
        }
    }

    /// Puts the pointer where the program wants it, if it is over one of the windows.
    pub(super) fn warp(&mut self, x: i32, y: i32) -> std::io::Result<()> {
        let (x, y) = self.to_desktop(x, y);
        let Some(w) = self.wins.get(&self.pointer.over).filter(|_| self.g.warp != 0) else { return Ok(()) };
        let (x, y) = (x - w.at.0, y - w.at.1);
        if x < 0 || y < 0 || x >= self.scale.up(w.shown.w) || y >= self.scale.up(w.shown.h) {
            return Ok(());
        }
        let surface = w.ids.surface;
        let (pointer, serial) = (self.g.pointer, self.pointer.entered);
        self.c.req(self.g.warp, 1, &[N(surface), N(pointer), int(x * 256), int(y * 256), N(serial)])
    }

    pub(super) fn update_cursor(&mut self) -> std::io::Result<()> {
        let want = cursor::current();
        if self.pointer.over == 0 || self.pointer.cursor == Some(want) || self.g.pointer == 0 {
            return Ok(());
        }
        self.pointer.cursor = Some(want);
        let serial = self.pointer.entered;
        // the names of wp_cursor_shape_device_v1 for the glyphs of the X11 cursor font
        let named = match cursor::shape(want) {
            Shape::Arrow => 1,
            Shape::Font(152) => 9,
            Shape::Font(150) => 6,
            Shape::Font(34) => 8,
            Shape::Font(114) => 19,
            Shape::Font(52) => 32,
            Shape::Font(14) => 29,
            Shape::Font(12) => 28,
            Shape::Font(108) => 26,
            Shape::Font(116) => 27,
            Shape::Font(60) => 4,
            Shape::Font(_) => 1,
            Shape::Bitmap { w, h, hot, black, mask } => {
                let times = self.scale.whole();
                let (buffer, hot) = match self.cursors.get(&want) {
                    Some(&c) => c,
                    None => {
                        let (black, mask) = (enlarge(&black, w, times), enlarge(&mask, w, times));
                        let px: Vec<u32> = black
                            .iter()
                            .zip(&mask)
                            .map(|(&black, &on)| if !on { 0 } else { 0xFF00_0000 | if black { 0 } else { 0xFF_FFFF } })
                            .collect();
                        let (buffer, file) = self.buffer(0, (w * times) as i32, (h * times) as i32, 0)?;
                        file.write_all_at(bytes_of(&px), 0)?;
                        let made = (buffer, ((hot.0 * times) as i32, (hot.1 * times) as i32));
                        self.cursors.insert(want, made);
                        made
                    }
                };
                if self.cursor_surface == 0 {
                    self.cursor_surface = self.c.id();
                    self.c.req(self.g.compositor, 0, &[N(self.cursor_surface)])?;
                }
                let surface = self.cursor_surface;
                self.c.req(self.g.pointer, 0, &[N(serial), N(surface), int(hot.0), int(hot.1)])?;
                return self.show(surface, buffer, (w * times) as i32, 0..h * times);
            }
        };
        if self.g.cursor_device != 0 {
            self.c.req(self.g.cursor_device, 1, &[N(serial), N(named)])?;
        }
        Ok(())
    }

    // ---- keyboard ----

    pub(super) fn keyboard_event(&mut self, opcode: u32, b: &[u8], lines: &mut Vec<String>) -> std::io::Result<()> {
        match opcode {
            0 => {
                if let Some(file) = self.c.files.pop_front() {
                    let mut text = vec![0; u32le(b, 4) as usize];
                    file.read_exact_at(&mut text, 0)?;
                    self.keymaps = Keymap::from_xkb(&String::from_utf8_lossy(&text));
                }
            }
            1 => {
                self.lost_focus = None;
                let surface = u32le(b, 4);
                self.focused = self.wins.values().any(|w| w.ids.surface == surface);
                let found = self.wins.iter().find(|(_, w)| w.ids.surface == surface && !w.shown.is_menu);
                if let Some((&id, _)) = found {
                    if self.unsettled.take().is_some_and(|when| when.elapsed() < SETTLE) {
                        let want = user::active_window();
                        if want != id
                            && let Some(w) = self.wins.get(&want)
                        {
                            let listed = w.ids.listed;
                            if listed != 0 {
                                self.set_state(listed, 1, true)?;
                            } // else it takes the keyboard when it appears
                            return Ok(());
                        }
                    }
                    lines.push(format!("focus {id}"));
                }
            }
            2 => {
                self.repeat = None;
                if std::mem::take(&mut self.focused) {
                    self.lost_focus = Some(Instant::now());
                }
            }
            3 => {
                let key = (u32le(b, 8) + 8).min(255) as u8; // the codes of X11 start at 8
                let Some(map) = self.keymaps.get(self.state.1).or(self.keymaps.first()) else { return Ok(()) };
                if u32le(b, 12) == 0 {
                    map.release(key, self.state.0, lines);
                    self.repeat.take_if(|r| r.key == key);
                } else {
                    map.press(key, self.state.0, lines);
                    if map.repeats(key) && self.repeat_info.0 > 0 {
                        let wait = Duration::from_millis(self.repeat_info.1 as u64);
                        self.repeat = Some(Repeat { key, next: Instant::now() + wait });
                    }
                }
            }
            4 => {
                let all = u32le(b, 4) | u32le(b, 8) | u32le(b, 12);
                self.state = (all as u16, u32le(b, 16) as usize);
            }
            5 => self.repeat_info = (u32le(b, 0), u32le(b, 4)),
            _ => {}
        }
        Ok(())
    }

    /// In Wayland each program repeats the key that is held.
    pub(super) fn repeat_key(&mut self, lines: &mut Vec<String>) {
        if let Some(r) = &mut self.repeat
            && Instant::now() >= r.next
            && let Some(map) = self.keymaps.get(self.state.1).or(self.keymaps.first())
        {
            r.next = Instant::now() + Duration::from_millis(1000 / self.repeat_info.0.max(1) as u64);
            map.press(r.key, self.state.0, lines);
        }
    }
}
