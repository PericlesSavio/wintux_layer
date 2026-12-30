//! The graphs of DirectShow, each one with the music or the film that it plays.

#![deny(unsafe_code)]

use std::collections::BTreeMap;

use wintux_core::film::Film;
use wintux_core::mp3::Decoder;
use wintux_core::pixels::Picture;
use wintux_core::sound::{CHANNELS, Speed, gain};
use wintux_core::wave::Wave;

use crate::display::Mode;
use crate::messages::Windows;
use crate::music::Notice;

/// The number of the device of MCI that plays films, after the ones of the disc and of the sequencer. It is also its
/// object among the graphs of DirectShow, where the others are places in memory.
pub const DEVICE: u32 = 3;
/// The numbers of the devices of MCI that play sounds, one for each that is open.
pub const FIRST_WAVE: u32 = 4;
pub const LAST_WAVE: u32 = 255;

#[derive(Default)]
pub struct Graphs {
    /// Each interface that the game has is an object, with how many users it has and the number of its graph.
    pub objects: BTreeMap<u32, (u32, u32)>,
    graphs: BTreeMap<u32, Graph>,
    last: u32,
}

pub enum Music {
    Mp3(Box<Decoder>),
    Film(Box<Film>),
    Wave(Box<Wave>),
}

impl Music {
    fn next(&mut self, count: usize) -> Vec<[f32; CHANNELS]> {
        match self {
            Self::Mp3(music) => music.next(count),
            Self::Film(film) => film.next(count),
            Self::Wave(wave) => wave.next(count),
        }
    }

    pub fn rewind(&mut self) {
        match self {
            Self::Mp3(music) => music.rewind(),
            Self::Film(film) => film.rewind(),
            Self::Wave(wave) => wave.go_to(0),
        }
    }
}

#[derive(Default)]
pub struct Graph {
    /// What the game chose to play.
    pub music: Option<Music>,
    /// The window of a film: the one that has it, and its corner, width and height.
    pub owner: u32,
    pub place: [u32; 4],
    pub is_playing: bool,
    /// The music ended, and the game was not told yet.
    pub has_ended: bool,
    /// What the commands of MCI tell to a window when it ends.
    pub told: Option<Notice>,
    /// The message that the game asked to have when it ends.
    pub notice: Option<Notice>,
    /// How fast it plays, when that is not as usual.
    pub speed: Option<Speed>,
    /// In hundredths of decibels, as in DirectSound.
    pub volume: i32,
    /// How much quieter the left side is, or the right one when it is negative.
    pub balance: i32,
}

impl Graphs {
    /// Returns the number of a new graph, which stays while an object has it.
    pub fn add(&mut self) -> u32 {
        self.last = self.last.wrapping_add(1);
        self.graphs.insert(self.last, Graph::default());
        self.last
    }

    /// The graph of an object.
    pub fn of(&mut self, object: u32) -> Option<&mut Graph> {
        let (_, graph) = self.objects.get(&object)?;
        self.graphs.get_mut(graph)
    }

    /// Forgets the graphs that no object has.
    pub fn clean(&mut self) {
        let objects = &self.objects;
        self.graphs.retain(|number, _| objects.values().any(|(_, graph)| graph == number));
    }

    /// The film that plays, its window and its place in it.
    fn film(&mut self) -> Option<(&Picture, u32, [u32; 4])> {
        self.graphs.values_mut().filter(|graph| graph.is_playing).find_map(|graph| match &mut graph.music {
            Some(Music::Film(film)) => {
                let [width, height] = film.size;
                let [left, top, ..] = graph.place;
                // The window has the size of the film, until the game says another one.
                let place = if graph.place[2..] == [0, 0] { [left, top, width, height] } else { graph.place };
                Some((film.picture()?, graph.owner, place))
            }
            _ => None,
        })
    }

    /// Adds the next moments of what plays. Returns what to tell to the windows, of what ended.
    pub fn mix(&mut self, frames: usize, sums: &mut Vec<[f32; CHANNELS]>) -> Vec<Notice> {
        let mut told = Vec::new();
        for graph in self.graphs.values_mut().filter(|graph| graph.is_playing) {
            let Some(music) = &mut graph.music else { continue };
            let moments = match &mut graph.speed {
                Some(speed) => speed.next(frames, |count| music.next(count)),
                None => music.next(frames),
            };
            if moments.len() < frames {
                (graph.is_playing, graph.has_ended) = (false, true);
                told.extend(graph.told.take());
                told.extend(graph.notice);
            }
            let gains = [gain(graph.volume - graph.balance.max(0)), gain(graph.volume + graph.balance.min(0))];
            sums.resize(frames.max(sums.len()), [0.0; CHANNELS]);
            for (sum, moment) in sums.iter_mut().zip(moments) {
                for channel in 0..CHANNELS {
                    sum[channel] += moment[channel] * gains[channel];
                }
            }
        }
        told
    }
}

/// Shows the film that plays over the picture of the screen, whose size may have changed just for the film.
pub fn show_film(screen: &mut Picture, mode: Mode, graphs: &mut Graphs, windows: &Windows) {
    let Some((film, owner, [left, top, width, height])) = graphs.film() else { return };
    let Mode { width: across, height: down, .. } = mode;
    if (screen.width, screen.height) != (across, down) {
        *screen = Picture { width: across, height: down, colors: vec![0; across as usize * down as usize] };
    }
    let [x, y, ..] = windows.place(owner).unwrap_or_default();
    let (left, top) = (left.cast_signed().saturating_add(x), top.cast_signed().saturating_add(y));
    screen.stretch(film, [left, top, width.cast_signed(), height.cast_signed()]);
}
