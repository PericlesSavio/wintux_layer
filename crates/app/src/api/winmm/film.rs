//! Films in `.avi`, through the commands of the Media Control Interface (MCI). Only what games ask for.

use wintux_core::film::Film;
use wintux_core::text::decode;

use crate::api::kernel32::{locate_existing, read_path};
pub use crate::graph::DEVICE;
use crate::graph::Music;
use crate::guest::Address;
use crate::music::{self, Notice};
use crate::state;

use super::cd_audio::{
    CLOSE, DEVICE_NOT_INSTALLED, FROM, INVALID_DEVICE_ID, NOTIFY, OPEN_TYPE, OPEN_TYPE_ID, OUT_OF_RANGE, PAUSE, PLAY,
    STATUS, STATUS_ITEM, STOP, UNSUPPORTED_FUNCTION, WAIT, not_found,
};
use super::midi::{CANNOT_LOAD, MODE, MODE_PLAY, MODE_STOP, OPEN_ELEMENT};

const WINDOW: u32 = 0x0841;
const PUT: u32 = 0x0842;
const WHERE: u32 = 0x0843;
const OPEN_WITH_PARENT: u32 = 0x2_0000;
const WINDOW_HANDLE: u32 = 0x1_0000;
/// `MCI_DGV_RECT` and `MCI_DGV_PUT_DESTINATION`: the place of the film in its window.
const IN_THE_WINDOW: u32 = 0x5_0000;
/// What a game asks where it is: the film as it was made, and the film in its window.
const SOURCE: u32 = 0x2_0000;
const DESTINATION: u32 = 0x4_0000;

/// Whether an open is for a film: a file for the player of films by its name, or a `.avi` one without the kind.
pub fn is_for_film(flags: u32, kind: u32, element: u32) -> bool {
    let read = |place: u32| Address(place).read_text(260).ok().flatten().map(|name| decode(&name).to_ascii_lowercase());
    flags & OPEN_ELEMENT != 0
        && match flags & (OPEN_TYPE | OPEN_TYPE_ID) {
            0 => read(element).is_some_and(|name| name.ends_with(".avi")),
            OPEN_TYPE => read(kind).is_some_and(|name| name == "avivideo"),
            _ => false,
        }
}

/// Opens a film, inside the window that the game gives. Only one at a time.
pub fn open(flags: u32, parameters: Address, element: u32) -> Result<(), u32> {
    let file =
        read_path(Address(element)).and_then(|path| Ok(locate_existing(&path)?.read()?)).map_err(|_| CANNOT_LOAD)?;
    let Some(film) = Film::new(file).filter(Film::has_picture) else {
        not_found("a film whose picture or sound is not known");
        return Err(CANNOT_LOAD);
    };
    let [_, _, _, _, _, _style, parent] =
        if flags & OPEN_WITH_PARENT == 0 { [0; 7] } else { parameters.read_numbers().map_err(|_| OUT_OF_RANGE)? };
    let mut graphs = state::get().graphs();
    if graphs.objects.contains_key(&DEVICE) {
        not_found("two films at the same time");
        return Err(DEVICE_NOT_INSTALLED);
    }
    let graph = graphs.add();
    graphs.objects.insert(DEVICE, (1, graph));
    if let Some(graph) = graphs.of(DEVICE) {
        (graph.music, graph.owner) = (Some(Music::Film(Box::new(film))), parent);
    }
    parameters.after(4).and_then(|to| to.write_numbers(&[DEVICE])).map_err(|_| OUT_OF_RANGE)
}

pub fn command(message: u32, flags: u32, parameters: Address) -> Result<(), u32> {
    let mut graphs = state::get().graphs();
    let graph = graphs.of(DEVICE).ok_or(INVALID_DEVICE_ID)?;
    match message {
        CLOSE => {
            let told = graph.told.take();
            graphs.objects.remove(&DEVICE);
            graphs.clean();
            drop(graphs);
            tell_stop(told);
        }
        STOP | PAUSE => {
            graph.is_playing = false;
            let told = graph.told.take();
            drop(graphs);
            tell_stop(told);
        }
        PUT if flags & !(WAIT | NOTIFY) == IN_THE_WINDOW => {
            let [_, place @ ..] = parameters.read_numbers::<5>().map_err(|_| OUT_OF_RANGE)?;
            graph.place = place;
        }
        WHERE if matches!(flags & !(WAIT | NOTIFY), SOURCE | DESTINATION) => {
            let Some(Music::Film(film)) = &graph.music else { return Err(INVALID_DEVICE_ID) };
            let [width, height] = film.size;
            let whole = [0, 0, width, height];
            let place = if flags & SOURCE != 0 || graph.place[2..] == [0, 0] { whole } else { graph.place };
            parameters.after(4).and_then(|to| to.write_numbers(&place)).map_err(|_| OUT_OF_RANGE)?;
        }
        WINDOW if flags & !(WAIT | NOTIFY) == WINDOW_HANDLE => {
            [_, graph.owner] = parameters.read_numbers().map_err(|_| OUT_OF_RANGE)?;
        }
        PLAY if flags & !(FROM | NOTIFY) == 0 => {
            if flags & FROM != 0 {
                let [_, from] = parameters.read_numbers().map_err(|_| OUT_OF_RANGE)?;
                if from != 0 {
                    not_found("a film from its middle");
                    return Err(OUT_OF_RANGE);
                }
                if let Some(film) = &mut graph.music {
                    film.rewind();
                }
            }
            let window = if flags & NOTIFY == 0 { None } else { parameters.read_u32().ok() };
            graph.told = window.map(|window| Notice::of_device(window, music::SUCCESSFUL, DEVICE));
            (graph.is_playing, graph.has_ended) = (true, false);
            drop(graphs);
            crate::sound::start();
        }
        STATUS if flags & !WAIT == STATUS_ITEM => {
            const LENGTH: u32 = 1;
            const POSITION: u32 = 2;
            const ITS_WINDOW: u32 = 0x4001;
            let [_, _, item] = parameters.read_numbers().map_err(|_| OUT_OF_RANGE)?;
            // Times are in frames, until the game asks for another format.
            let [length, passed] = match &graph.music {
                Some(Music::Film(film)) => film.frames(),
                _ => [0; 2],
            };
            let answer = match item {
                LENGTH => length,
                // The sound may be shorter than the picture.
                POSITION if graph.has_ended => length,
                POSITION => passed,
                MODE if graph.is_playing => MODE_PLAY,
                MODE => MODE_STOP,
                // The one that the game gave: the film has none of its own.
                ITS_WINDOW => graph.owner,
                _ => {
                    not_found(&format!("the status {item:#x} of a film"));
                    return Err(UNSUPPORTED_FUNCTION);
                }
            };
            parameters.after(4).and_then(|to| to.write_numbers(&[answer])).map_err(|_| OUT_OF_RANGE)?;
        }
        _ => {
            not_found(&format!("the command {message:#x} with the flags {flags:#x}, for a film"));
            return Err(UNSUPPORTED_FUNCTION);
        }
    }
    Ok(())
}

/// Tells the window of a film that it was stopped before its end.
fn tell_stop(told: Option<Notice>) {
    if let Some(notice) = told {
        notice.ending(music::ABORTED).post();
    }
}
