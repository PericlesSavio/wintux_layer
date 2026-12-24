//! The graphs of DirectShow, each one with the music that it plays.

#![deny(unsafe_code)]

use std::collections::BTreeMap;

use wintux_core::mp3::Decoder;
use wintux_core::sound::{CHANNELS, gain};

#[derive(Default)]
pub struct Graphs {
    /// Each interface that the game has is an object, with how many users it has and the number of its graph.
    pub objects: BTreeMap<u32, (u32, u32)>,
    graphs: BTreeMap<u32, Graph>,
    last: u32,
}

#[derive(Default)]
pub struct Graph {
    /// What the game chose to play.
    pub music: Option<Decoder>,
    pub is_playing: bool,
    /// The music ended, and the game was not told yet.
    pub has_ended: bool,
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

    /// Adds the next moments of what plays.
    pub fn mix(&mut self, frames: usize, sums: &mut Vec<[f32; CHANNELS]>) {
        for graph in self.graphs.values_mut().filter(|graph| graph.is_playing) {
            let Some(music) = &mut graph.music else { continue };
            let moments = music.next(frames);
            if moments.len() < frames {
                (graph.is_playing, graph.has_ended) = (false, true);
            }
            let gains = [gain(graph.volume - graph.balance.max(0)), gain(graph.volume + graph.balance.min(0))];
            sums.resize(frames.max(sums.len()), [0.0; CHANNELS]);
            for (sum, moment) in sums.iter_mut().zip(moments) {
                for channel in 0..CHANNELS {
                    sum[channel] += moment[channel] * gains[channel];
                }
            }
        }
    }
}
