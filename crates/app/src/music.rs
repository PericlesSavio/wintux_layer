//! The music of the disc, which a CD-ROM drive plays by itself, beside the sounds of the game.

#![deny(unsafe_code)]

use std::os::unix::fs::FileExt;
use std::sync::Arc;

use wintux_core::sound::CHANNELS;

use crate::clock;
use crate::file::Image;
use crate::messages::Message;
use crate::state;

/// What a game is told when the music ends.
const MM_MCINOTIFY: u32 = 0x3B9;
pub const SUCCESSFUL: u32 = 1;
pub const SUPERSEDED: u32 = 2;
pub const ABORTED: u32 = 4;

/// The only device: there is one drive.
pub const DEVICE: u32 = 1;

const FRAME: usize = 4;

/// A place in the music of a disc: the track, by its order, and the byte in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub track: usize,
    pub byte: u64,
}

#[derive(Default)]
pub struct Player {
    pub is_open: bool,
    /// Times are tracks, minutes, seconds and sectors.
    pub has_track_times: bool,
    /// The game asks for lengths in milliseconds.
    pub has_milliseconds: bool,
    disc: Option<Arc<Image>>,
    at: Option<Place>,
    until: Place,
    is_playing: bool,
    /// The window that is told when the music ends.
    window: Option<u32>,
}

impl Player {
    /// Plays a disc between two places, and tells a window at the end, if there is one.
    pub fn play(&mut self, disc: Arc<Image>, from: Place, until: Place, window: Option<u32>) {
        self.tell(SUPERSEDED);
        (self.disc, self.at, self.until, self.is_playing, self.window) = (Some(disc), Some(from), until, true, window);
    }

    /// Where it stopped, if it was on the same disc.
    pub fn place(&self, disc: &Arc<Image>) -> Option<Place> {
        self.at.filter(|_| self.disc.as_ref().is_some_and(|playing| Arc::ptr_eq(playing, disc)))
    }

    pub fn is_playing(&self) -> bool {
        self.is_playing
    }

    /// Goes to a place, and stays there until it plays.
    pub fn seek(&mut self, disc: Arc<Image>, to: Place) {
        self.stop();
        (self.disc, self.at) = (Some(disc), Some(to));
    }

    /// Stops where it is.
    pub fn stop(&mut self) {
        self.is_playing = false;
        self.tell(ABORTED);
    }

    fn tell(&mut self, how: u32) {
        if let Some(window) = self.window.take() {
            tell(window, how);
        }
    }

    /// The next moments of the music, which may be fewer than asked for, or none.
    pub fn take(&mut self, frames: usize) -> Vec<[f32; CHANNELS]> {
        let (Some(disc), Some(mut at)) = (self.disc.clone(), self.at) else { return Vec::new() };
        if !self.is_playing {
            return Vec::new();
        }
        let mut data = vec![0; frames * FRAME];
        let mut done = 0;
        while done < data.len() && at < self.until {
            let Some(track) = disc.music.get(at.track) else { break };
            let end =
                if at.track == self.until.track { self.until.byte } else { track.end.saturating_sub(track.start) };
            if at.byte >= end {
                at = Place { track: at.track + 1, byte: 0 };
                continue;
            }
            let wanted = (data.len() - done).min(usize::try_from(end - at.byte).unwrap_or(usize::MAX));
            match track.file.read_at(&mut data[done..done + wanted], track.start + at.byte) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    done += count;
                    at.byte += count as u64;
                }
            }
        }
        self.at = Some(at);
        if done < data.len() {
            self.is_playing = false;
            self.tell(SUCCESSFUL);
        }
        data[..done - done % FRAME]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| [[bytes[0], bytes[1]], [bytes[2], bytes[3]]].map(|value| f32::from(i16::from_le_bytes(value))))
            .collect()
    }
}

/// Posts to the window that the music of the disc ended, and how.
pub fn tell(window: u32, how: u32) {
    tell_from(window, how, DEVICE);
}

/// The next moments of the music of the disc, of the sequencer and of DirectShow, together.
pub fn next(frames: usize) -> Vec<[f32; CHANNELS]> {
    let mut music = state::get().music().take(frames);
    let mut sequencer = state::get().sequencer();
    if sequencer.is_playing() || sequencer.live.is_some() {
        music.resize(frames, [0.0; CHANNELS]);
        sequencer.add(&mut music);
    }
    drop(sequencer);
    // The windows are told with the graphs free.
    let told = state::get().graphs().mix(frames, &mut music);
    told.into_iter().for_each(Notice::post);
    music
}

/// Posts to the window that the music of a device ended, and how.
pub fn tell_from(window: u32, how: u32, device: u32) {
    Notice::of_device(window, how, device).post();
}

/// What a window is told when the music ends.
#[derive(Clone, Copy)]
pub struct Notice {
    pub window: u32,
    pub number: u32,
    pub first: u32,
    pub second: u32,
}

impl Notice {
    /// That the music of a device of MCI ended, and how.
    pub const fn of_device(window: u32, how: u32, device: u32) -> Self {
        Self { window, number: MM_MCINOTIFY, first: how, second: device }
    }

    /// The same, of a device that ended in another way.
    pub const fn ending(self, how: u32) -> Self {
        Self { first: how, ..self }
    }

    pub fn post(self) {
        let Self { window, number, first, second } = self;
        let mut windows = state::get().windows();
        let Some(owner) = windows.get(window).map(|window| window.thread) else { return };
        let pointer = windows.pointer;
        windows.post(owner, Message { window, number, first, second, time: clock::milliseconds(), pointer });
    }
}
