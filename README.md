# WinTux Layer

Runs Windows games from 3.x to the XP era, of 16 and 32 bits, on Linux. The code of the game runs directly on the CPU;
WinTux Layer implements only its calls to Windows. It is not an emulator, and not a replacement for Wine.

![BHunter (1999) running in a window of WinTux Layer, with its menu bar](screenshots/bhunter.png)

## Compatibility

**37 games are playable: see the
[compatibility list](https://github.com/PericlesSavio/wintux_layer/blob/main/docs/COMPATIBILITY.md)**, with what each one
needs and what is missing. Other games are likely to stop at something that is not implemented yet.

## Why it exists

WinTux Layer does not compete with Wine or Proton, and does not try to. Thanks to them I moved to Linux, and I am happy
with it. It is one more alternative: light and simple, a single program with nothing to install or set up. It exists
because I needed to run a game that neither of them ran, and I already had most of this code ready in an older version
of it. It grows one game at a time, as they are needed.

**Made with AI:** the code and the documentation were written with Claude Code (model Claude Opus 5.5), directed,
tested and reviewed by the author.

## Use

    wintux                                       # opens a window, where a game is chosen in the menu
    wintux GAME.EXE                              # plays, in a window whose size can be changed
    wintux --cd GAME.ISO GAME.EXE                # the same, with the disc of the game, an image or a folder, in drive D:
    wintux --full-screen GAME.EXE                # plays, in the full screen
    wintux --volume 27 GAME.EXE                  # plays, with 27% of its volume. '--mute' is the same as 0
    wintux --save --cd GAME.ISO GAME.EXE         # from now on, 'wintux GAME.EXE' has this disc. Also for the others
    wintux --check GAME.EXE                      # lists what a game needs from Windows, without running it
    wintux --report GAME.EXE                     # plays, and at the end explains how it ended
    wintux --capture 5 PICTURE.PNG GAME.EXE      # runs for 5 seconds without a screen and saves what it was showing

All of them except `--check` may also come after the game: `wintux GAME.EXE --cd GAME.ISO`. Any other argument there is
for the game, and so is everything after `--`.

### In the window

- The menu, in English, Portuguese or Spanish, opens a game (also one of the last played), chooses its disc, and changes
  the sound, the screen, the fixes and the shortcuts.
- Shortcuts, which the game does not see: `Alt+Enter` full screen, `PageUp` and `PageDown` volume, `Delete` mute, `F12`
  a picture of the screen, in the folder `wintux` of your pictures. Other keys can be chosen in the menu **Shortcuts**.
- Closing the window asks the game to close, so that it can save; closing it again ends it at once.
- When a game stops because of an error, a box says where its report was saved, in `~/.local/state/wintux`.

### Discs

The disc of a game is in drive `D:`: an `.iso`, a `.bin`, a `.cue` with its files, or a folder. Only a `.cue` has the
music tracks of the disc. Protected discs are not supported.

### Network and the pretend room

There is no network: games are played alone, and multiplayer does not work. But some games of the time prepare a room
of DirectPlay, the part of DirectX for multiplayer, even for one player. Without it, their menu opens, but no match
starts. Icewind Dale is one of them.

For these games, WinTux Layer pretends that there is a room. When the game asks for a connection to nobody, the answer
is yes, and it goes on with its only player. Nothing leaves the computer: no connection is opened. A real one, such as
TCP/IP or a modem, is refused. It works by itself, with nothing to turn on.

### Requirements

Wayland or X11, PulseAudio or PipeWire, and `kdialog` or `zenity` for the boxes. MIDI music needs a SoundFont bank:
FluidR3 GM, from the package `fluid-soundfont-gm` (`soundfont-fluid` in Arch), or any bank in
`~/.local/share/soundfonts/default.sf2`.

### Games of Windows 3.x

`wintux JEZZBALL.EXE` opens a 16-bit game. This is a test, and JezzBall is the game it is for. It needs a kernel that
runs 16-bit code.

The game is inside the window of WinTux Layer, on a desktop of 640x480. Without **Windows 3.x games in this window**,
in the menu **Game**, each window of the game is a window of the desktop, as on Windows 3.1, with X11 or XWayland; the
change is for the next time that a game opens. In both cases, when a game that was chosen in the window ends, the
window comes back to choose another one.

`--cd`, `--report` and `--capture` with a `.wav` do not work with these games. `--window` and `--full-screen` only work
when they are inside the window.

## Settings

Each game has a section in `~/.config/wintux/games.conf`, written by `--save` and when the game ends, and editable:

    [/home/user/games/Game.exe]
    cd = /home/user/discs/Game.iso
    window = no
    volume = 27
    hide-pointer = yes

`hide-pointer`, also in the menu **Screen**, hides the pointer of the system over games that draw their own. The command
line wins over this file.

`inside = no`, in the section `[windows-3.x]`, is the choice of the menu **Game** for the games of Windows 3.x.

The shortcuts are in `~/.config/wintux/shortcuts.conf`, for all the games. What a game keeps in the registry of Windows
is written beside its program, in `wintux.reg`, in the format of the `.reg` files; the programs of a folder share it.

## Getting it

Each version is in the [releases](https://github.com/PericlesSavio/wintux_layer/releases): a `.tar.gz` with the
`wintux` program, which runs on any 64-bit or 32-bit Linux of a PC without anything to install. Unpack it and run
`./wintux GAME.EXE`, or put `wintux` in a folder of the `PATH`, such as `~/.local/bin`.

## Building

It is built from the source with [rustup](https://rustup.rs), which installs the pinned Rust version and its targets by
itself.

    make build    # target/i586-unknown-linux-musl/release/wintux
    make check    # formatting, lints and tests

## Layout

- `.github/workflows/release.yml`: makes a release, with the program, for each tag `v*`.
- `assets`: what goes inside the executable: the letters of the menu, the fonts for the games, and the texts of the
  menu in `i18n`, one file for each language besides English, which is in the code.
- `crates/app`: the `wintux` executable.
- `crates/win16`: the 16-bit programs, apart from everything else.
- `crates/core`: logic without `unsafe` code and without access to the system.
- `docs`: the compatibility list.
- `screenshots`: the pictures of this file.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE). The letters of the menu are from [Spleen](https://github.com/fcambus/spleen),
by Frederic Cambus, with [its own license](assets/fonts/spleen-LICENSE.txt). The TrueType fonts that games ask for, and
do not bring, are drawn with [Liberation Sans](https://github.com/liberationfonts/liberation-fonts), under the [SIL Open
Font License](assets/fonts/liberation-LICENSE.txt). The tables of Windows Media Video 9, of VP3 and of Indeo 3 are from
[FFmpeg](https://ffmpeg.org), under the LGPL, version 2.1 or later.

Copyright (C) 2026 Péricles S.

The letters of the 16-bit programs are from the X.Org Helvetica, with
[its own license](assets/fonts/helvetica-LICENSE.txt). The reader of help files is adapted from
[Mullion](https://github.com/MullionOS/mullion), under the [MIT license](crates/win16/src/help-LICENSE.txt).
