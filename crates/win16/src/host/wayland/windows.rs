//! The windows: each surface of the program becomes one, and its pixels go there.

use super::*;

impl Host {
    pub(super) fn sync(&mut self) -> std::io::Result<()> {
        let list = user::surfaces();
        // the last ones first: a menu goes before the window it belongs to
        let gone: Vec<u32> = self.wins.keys().filter(|id| !list.iter().any(|f| f.id == **id)).copied().collect();
        for id in gone.into_iter().rev() {
            self.remove(id)?;
        }
        for f in &list {
            // a menu that moved is another one
            let moved =
                |w: &Win| w.shown.is_menu && (w.shown.x, w.shown.y, w.shown.w, w.shown.h) != (f.x, f.y, f.w, f.h);
            if self.wins.get(&f.id).is_some_and(moved) {
                self.remove(f.id)?;
            }
            if !self.wins.contains_key(&f.id) && !self.create(f)? {
                continue;
            }
            self.update(f)?;
        }
        Ok(())
    }

    pub(super) fn remove(&mut self, id: u32) -> std::io::Result<()> {
        let Some(w) = self.wins.remove(&id) else { return Ok(()) };
        self.destroy(&w.ids)?;
        for b in &w.buffers {
            self.drop_buffer(b.id)?;
        }
        if !w.shown.is_menu {
            self.unsettled = Some(Instant::now());
        }
        if self.moving == Some(id) {
            self.moving = None;
        }
        if self.pointer.over == id {
            self.pointer.over = 0;
        }
        Ok(())
    }

    pub(super) fn destroy(&mut self, ids: &Ids) -> std::io::Result<()> {
        if ids.listed != 0 {
            self.c.req(ids.listed, 7, &[])?;
        }
        for id in [ids.place, ids.role, ids.frame, ids.surface] {
            if id != 0 {
                self.c.req(id, 0, &[])?;
            }
        }
        for id in [ids.listed, ids.place, ids.role, ids.frame, ids.surface] {
            self.objects.remove(&id);
        }
        Ok(())
    }

    /// Surface and `xdg_surface`.
    fn frame(&mut self, id: u32) -> std::io::Result<Ids> {
        let surface = self.c.id();
        self.c.req(self.g.compositor, 0, &[N(surface)])?;
        let frame = self.object(Object::Frame(id));
        self.c.req(self.g.base, 2, &[N(frame), N(surface)])?;
        Ok(Ids { surface, frame, ..Default::default() })
    }

    pub(super) fn toplevel(&mut self, id: u32, title: &str, at: (i32, i32)) -> std::io::Result<Ids> {
        let mut ids = self.frame(id)?;
        ids.role = self.object(Object::Toplevel(id));
        self.c.req(ids.frame, 1, &[N(ids.role)])?;
        self.c.req(ids.role, 2, &[S(title)])?;
        let class = format!("{}.{}", crate::host::name(), self.name);
        self.c.req(ids.role, 3, &[S(&class)])?;
        ids.place = self.c.id();
        self.c.req(self.g.shell, 0, &[N(ids.place), N(ids.surface)])?;
        self.c.req(ids.place, 2, &[int(at.0), int(at.1)])?;
        Ok(ids)
    }

    /// `false` if it has to wait for another window.
    fn create(&mut self, f: &Surface) -> std::io::Result<bool> {
        let at = self.to_desktop(f.x, f.y);
        let ids = if f.is_menu {
            let Some(ids) = self.popup(f)? else { return Ok(false) };
            ids
        } else {
            let ids = self.toplevel(f.id, &f.title, at)?;
            self.fix_size(ids.role, f)?;
            if self.icon == 0 {
                self.make_icon()?;
            }
            if self.icon != 0 {
                self.c.req(self.g.icons, 2, &[N(ids.role), N(self.icon)])?;
            }
            ids
        };
        self.c.req(ids.surface, 6, &[])?; // asks for the first configure
        let now = Instant::now();
        let mut shown = f.clone();
        (shown.owner, shown.minimized) = (0, false);
        self.wins.insert(
            f.id,
            Win {
                ids,
                shown,
                configured: false,
                mapped: false,
                created: now,
                changed: now,
                at,
                moved: false,
                outdated: None,
                above: false,
                minimized: false,
                size: (0, 0),
                px: Vec::new(),
                large: Vec::new(),
                damage: NONE,
                buffers: Vec::new(),
            },
        );
        Ok(true)
    }

    fn popup(&mut self, f: &Surface) -> std::io::Result<Option<Ids>> {
        let shows = |id: &u32| self.wins.get(id).is_some_and(|w| w.mapped && !w.shown.is_menu);
        let Some(owner) = [f.owner, user::active_window()].into_iter().find(shows) else { return Ok(None) };
        let owner = &self.wins[&owner];
        let (parent, at) = (owner.ids.frame, owner.at);
        let (x, y) = self.to_desktop(f.x, f.y);
        let mut ids = self.frame(f.id)?;
        let positioner = self.c.id();
        self.c.req(self.g.base, 1, &[N(positioner)])?;
        self.c.req(positioner, 1, &[int(self.scale.up(f.w)), int(self.scale.up(f.h))])?;
        self.c.req(positioner, 2, &[N(0), N(0), N(1), N(1)])?; // from the corner of the window
        self.c.req(positioner, 3, &[N(5)])?; // anchor: top left
        self.c.req(positioner, 4, &[N(8)])?; // gravity: bottom right
        self.c.req(positioner, 6, &[int(x - at.0), int(y - at.1)])?;
        ids.role = self.c.id();
        // without a grab: a click in another program takes the keyboard away, and that closes the menu
        self.c.req(ids.frame, 2, &[N(ids.role), N(parent), N(positioner)])?;
        self.c.req(positioner, 0, &[])?;
        Ok(Some(ids))
    }

    /// Only the program changes the size: the frame of the window is part of the picture.
    fn fix_size(&mut self, role: u32, f: &Surface) -> std::io::Result<()> {
        let (w, h) = (self.scale.up(f.w), self.scale.up(f.h));
        self.c.req(role, 7, &[int(w), int(h)])?;
        self.c.req(role, 8, &[int(w), int(h)])
    }

    fn make_icon(&mut self) -> std::io::Result<()> {
        let Some(px) = cursor::icon().filter(|_| self.g.icons != 0) else { return Ok(()) };
        let (w, h) = (px[0], px[1]);
        if w != h || px.len() != 2 + (w * h) as usize {
            return Ok(());
        }
        let (buffer, file) = self.buffer(0, w as i32, h as i32, 0)?;
        file.write_all_at(bytes_of(&px[2..]), 0)?;
        self.icon = self.c.id();
        self.c.req(self.g.icons, 1, &[N(self.icon)])?;
        self.c.req(self.icon, 2, &[N(buffer), N(1)])
    }

    fn update(&mut self, f: &Surface) -> std::io::Result<()> {
        let mut f = f.clone();
        let Some(w) = self.wins.get(&f.id) else { return Ok(()) };
        let (ids, old) = (w.ids, w.shown.clone());
        let mut commit = false;
        if user::dragged() == Some(f.id) || self.moving == Some(f.id) {
            (f.x, f.y) = (old.x, old.y); // it is the window manager that moves it
        } else if w.outdated == Some((f.x, f.y)) {
            (f.x, f.y) = (old.x, old.y);
        } else if w.outdated.is_some() {
            self.wins.get_mut(&f.id).unwrap().outdated = None;
        }
        if !f.is_menu {
            if f.title != old.title {
                self.c.req(ids.role, 2, &[S(&f.title)])?;
            }
            if f.owner != old.owner {
                match self.wins.get(&f.owner).filter(|o| o.mapped) {
                    Some(owner) => {
                        let parent = owner.ids.role;
                        self.c.req(ids.role, 1, &[N(parent)])?;
                    }
                    None => f.owner = old.owner, // when it appears
                }
            }
            if (f.w, f.h) != (old.w, old.h) {
                self.fix_size(ids.role, &f)?;
                commit = true;
            }
            if (f.x, f.y) != (old.x, old.y) {
                let (x, y) = self.to_desktop(f.x, f.y);
                self.c.req(ids.place, 2, &[int(x), int(y)])?;
                commit = true;
            }
        }
        let mapped = self.wins[&f.id].mapped;
        let win = self.wins.get_mut(&f.id).unwrap();
        if commit {
            win.changed = Instant::now();
            win.moved = false;
        }
        win.shown = f.clone();
        if !mapped {
            if !win.configured || (win.created.elapsed() < MAP_DELAY && !f.is_menu) {
                if commit {
                    self.c.req(ids.surface, 6, &[])?;
                }
                return Ok(());
            }
            win.mapped = true;
            win.changed = Instant::now();
            if !f.is_menu {
                self.unsettled = Some(Instant::now());
            }
        }
        let painted = self.paint(f.id)?;
        if commit && !painted {
            self.c.req(ids.surface, 6, &[])?;
        }
        if ids.listed != 0 {
            if f.z > old.z && f.id == user::active_window() && self.lost_focus.is_none() && mapped {
                self.set_state(ids.listed, 1, true)?; // to the front
            }
            let win = &self.wins[&f.id];
            let (above, minimized) = (win.above, win.minimized);
            if f.above != above {
                self.set_state(ids.listed, 0x10, f.above)?;
            }
            if f.minimized != old.minimized && f.minimized != minimized {
                self.set_state(ids.listed, 2, f.minimized)?;
            }
            self.wins.get_mut(&f.id).unwrap().above = f.above;
        } else if !f.is_menu {
            // the desktop has not listed it yet: next time
            self.wins.get_mut(&f.id).unwrap().shown.minimized = false;
        }
        Ok(())
    }

    /// State of a window: 1 active, 2 minimized, 0x10 above the others.
    pub(super) fn set_state(&mut self, listed: u32, flag: u32, on: bool) -> std::io::Result<()> {
        self.c.req(listed, 0, &[N(flag), N(if on { flag } else { 0 })])
    }

    /// A buffer of zeros. Format 0 has transparency and 1 does not.
    pub(super) fn buffer(&mut self, of: u32, w: i32, h: i32, format: u32) -> std::io::Result<(u32, File)> {
        let bytes = w * h * 4;
        let file = shared_file(bytes as usize)?;
        let pool = self.c.id();
        self.c.send(self.g.shm, 0, &[N(pool), int(bytes)], Some(&file))?;
        let id = self.object(Object::Buffer(of));
        self.c.req(pool, 0, &[N(id), N(0), int(w), int(h), int(w * 4), N(format)])?;
        self.c.req(pool, 1, &[])?;
        Ok((id, file))
    }

    pub(super) fn drop_buffer(&mut self, id: u32) -> std::io::Result<()> {
        self.objects.remove(&id);
        self.c.req(id, 0, &[])
    }

    pub(super) fn show(&mut self, surface: u32, buffer: u32, w: i32, rows: Range<usize>) -> std::io::Result<()> {
        self.c.req(surface, 1, &[N(buffer), N(0), N(0)])?;
        self.c.req(surface, 9, &[N(0), N(rows.start as u32), int(w), N(rows.len() as u32)])?;
        self.c.req(surface, 6, &[])
    }

    /// Sends the rows that changed since the last time. `false` if there was nothing to send, or no free buffer.
    fn paint(&mut self, id: u32) -> std::io::Result<bool> {
        let Some((pw, ph, px)) = user::render(id) else { return Ok(false) };
        let scale = self.scale;
        let (width, height) = (scale.up(pw), scale.up(ph));
        let Some(w) = self.wins.get_mut(&id) else { return Ok(false) };
        let mut old = Vec::new();
        let rows = if w.size == (pw, ph) {
            changed_rows(&w.px, &px, pw as usize)
        } else {
            old = std::mem::take(&mut w.buffers);
            w.large = vec![0; (width * height) as usize];
            Some(0..ph as usize)
        };
        if let Some(rows) = rows {
            let (first, large) = scale.rows(&px, pw as usize, rows);
            let start = first * width as usize;
            w.large[start..start + large.len()].copy_from_slice(&large);
            let changed = first..first + large.len() / width as usize;
            w.damage = if w.size == (pw, ph) { union(&w.damage, &changed) } else { changed.clone() };
            for b in &mut w.buffers {
                b.stale = union(&b.stale, &changed);
            }
            (w.size, w.px) = ((pw, ph), px);
        }
        if w.damage.is_empty() {
            return Ok(false);
        }
        let free = match w.buffers.iter().position(|b| !b.busy) {
            Some(i) => i,
            None if w.buffers.len() < 3 => {
                let (buffer, file) = self.buffer(id, width, height, 1)?;
                let w = self.wins.get_mut(&id).unwrap();
                w.buffers.push(Buffer { id: buffer, file, busy: false, stale: 0..height as usize });
                w.buffers.len() - 1
            }
            None => return Ok(false), // the compositor still has them all
        };
        let w = self.wins.get_mut(&id).unwrap();
        let b = &mut w.buffers[free];
        let line = width as usize;
        let stale = std::mem::replace(&mut b.stale, NONE);
        b.file
            .write_all_at(bytes_of(&w.large[stale.start * line..stale.end * line]), (stale.start * line * 4) as u64)?;
        b.busy = true;
        let (buffer, surface) = (b.id, w.ids.surface);
        let damage = std::mem::replace(&mut w.damage, NONE);
        self.show(surface, buffer, width, damage)?;
        for b in old {
            self.drop_buffer(b.id)?;
        }
        Ok(true)
    }
}
