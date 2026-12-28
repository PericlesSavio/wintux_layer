//! The mixer of the sound card, for games that open it without asking whether there is one, and complain without it. It
//! has the two lines that every card has, the one of the speakers and the one of the recording, with no volumes to
//! change: the user changes the volume in the menu. `mixerGetNumDevs` still says that there is none.

use crate::guest::Address;

const BAD_DEVICE: u32 = 2;
const INVALID_HANDLE: u32 = 5;
const INVALID_PARAMETER: u32 = 11;
/// `MIXERR_INVALLINE` and `MIXERR_INVALCONTROL`.
const INVALID_LINE: u32 = 1024;
const INVALID_CONTROL: u32 = 1025;

/// The only mixer, which has nothing that changes.
const HANDLE: u32 = 0x4D58;

/// The size of a `MIXERLINE`, and the places in it.
const LINE_SIZE: usize = 168;
const DESTINATION_AT: usize = 4;
const LINE_AT: usize = 12;
const KIND_AT: usize = 24;

/// `MIXERLINE_COMPONENTTYPE_DST_SPEAKERS` and `MIXERLINE_COMPONENTTYPE_DST_WAVEIN`, with their names. The place of each
/// here is its number.
const DESTINATIONS: [(u32, &[u8]); 2] = [(4, b"Volume"), (7, b"Recording")];
/// What the number of a destination has more, as a line.
const FIRST_LINE: u32 = 0xFFFF_0000;

pub extern "stdcall" fn mixer_open(to: Address, device: u32, _callback: u32, _user: u32, _flags: u32) -> u32 {
    if device != 0 {
        return BAD_DEVICE;
    }
    match to.write_u32(HANDLE) {
        Ok(()) => 0,
        Err(_) => INVALID_PARAMETER,
    }
}

pub extern "stdcall" fn mixer_close(mixer: u32) -> u32 {
    if mixer == HANDLE { 0 } else { INVALID_HANDLE }
}

/// `mixerGetDevCaps(mixer, to, size)`: its `MIXERCAPS`. The mixer comes by its number or as it was opened.
pub extern "stdcall" fn mixer_details(mixer: u32, to: Address, size: u32) -> u32 {
    if ![0, HANDLE].contains(&mixer) {
        return BAD_DEVICE;
    }
    const VERSION: u32 = 0x0400;
    const VERSION_AT: usize = 4;
    const NAME_AT: usize = 8;
    const NAME: &[u8] = b"WinTux Layer";
    const COUNT_AT: usize = 44;
    let mut details = [0; 48];
    details[VERSION_AT..VERSION_AT + 4].copy_from_slice(&VERSION.to_le_bytes());
    details[NAME_AT..NAME_AT + NAME.len()].copy_from_slice(NAME);
    details[COUNT_AT] = DESTINATIONS.len().to_le_bytes()[0];
    let size = usize::try_from(size).unwrap_or(usize::MAX).min(details.len());
    match to.write(&details[..size]) {
        Ok(()) => 0,
        Err(_) => INVALID_PARAMETER,
    }
}

pub extern "stdcall" fn mixer_get_line_info(_mixer: u32, line: Address, flags: u32) -> u32 {
    let mut asked = [0; LINE_SIZE];
    if line.read(&mut asked).is_err() {
        return INVALID_PARAMETER;
    }
    let Some(answer) = describe(&asked, flags) else { return INVALID_LINE };
    match line.write(&answer) {
        Ok(()) => 0,
        Err(_) => INVALID_PARAMETER,
    }
}

/// The `MIXERLINE` of the line that the game asks for in another: by its destination, by its number or by its kind.
fn describe(asked: &[u8; LINE_SIZE], flags: u32) -> Option<[u8; LINE_SIZE]> {
    const WAY: u32 = 0x0F;
    const BY_DESTINATION: u32 = 0;
    const BY_LINE: u32 = 2;
    const BY_KIND: u32 = 3;
    const ACTIVE: u32 = 1;
    const FLAGS_AT: usize = 16;
    const CHANNELS_AT: usize = 28;
    const SHORT_NAME_AT: usize = 40;
    const NAME_AT: usize = 56;

    let number = |at: usize| u32::from_le_bytes([asked[at], asked[at + 1], asked[at + 2], asked[at + 3]]);
    let wanted = match flags & WAY {
        BY_DESTINATION => number(DESTINATION_AT),
        BY_LINE => number(LINE_AT).checked_sub(FIRST_LINE)?,
        BY_KIND => (0..).zip(DESTINATIONS).find(|(_, (kind, _))| *kind == number(KIND_AT))?.0,
        // The destinations have no sources, and no device of its own.
        _ => return None,
    };
    let (kind, name) = DESTINATIONS.get(usize::try_from(wanted).ok()?)?;
    let mut line = [0; LINE_SIZE];
    line[..4].copy_from_slice(&asked[..4]);
    for (at, value) in [
        (DESTINATION_AT, wanted),
        (LINE_AT, FIRST_LINE + wanted),
        (FLAGS_AT, ACTIVE),
        (KIND_AT, *kind),
        (CHANNELS_AT, 2),
    ] {
        line[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    for at in [SHORT_NAME_AT, NAME_AT] {
        line[at..at + name.len()].copy_from_slice(name);
    }
    Some(line)
}

/// No line has a control, such as a volume.
pub extern "stdcall" fn no_control(_mixer: u32, _details: u32, _flags: u32) -> u32 {
    INVALID_CONTROL
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_found_by_their_kind_and_number() {
        let mut asked = [0; LINE_SIZE];
        asked[KIND_AT] = 7;
        let line = describe(&asked, 3).expect("the line of the recording");
        assert_eq!(line[DESTINATION_AT], 1);
        assert_eq!(line[LINE_AT..LINE_AT + 4], 0xFFFF_0001_u32.to_le_bytes());
        assert_eq!(describe(&line, 2), Some(line));
        assert_eq!(describe(&line, 0), Some(line));
    }

    #[test]
    fn there_are_no_other_lines() {
        let mut asked = [0; LINE_SIZE];
        asked[DESTINATION_AT] = 2;
        for way in 0..5 {
            assert_eq!(describe(&asked, way), None);
        }
    }
}
