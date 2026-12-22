# WinTux Layer

Runs 32-bit Windows games from the 95 to the XP era on Linux, one by one; 16-bit games of Windows 3.1 may come later.
Game code runs directly on the CPU; only the calls to Windows are implemented here. It is not an emulator and not a
general replacement for Wine.

**Status: first games.** Hexplore (1998), StarCraft (1998) and BHunter (1999) are playable; BHunter has minor bugs.
Expect any other game to stop at something that is not implemented yet.
See the [compatibility list](docs/COMPATIBILITY.md).

![BHunter (1999) running in a window of WinTux Layer, with its menu bar](screenshots/bhunter.png)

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
    wintux --check GAME.EXE                      # lists what a 32-bit game needs from Windows, without running it
    wintux --report GAME.EXE                     # plays, and at the end explains how it ended
    wintux --capture 5 PICTURE.PNG GAME.EXE      # runs for 5 seconds without a screen and saves what it was showing

All of them except `--check` may also come after the game: `wintux GAME.EXE --cd GAME.ISO`. Any other argument there is
for the game, and so is everything after `--`.

While a game runs, `Alt+Enter` changes between the full screen and a window, `PageUp` and `PageDown` change the volume,
which is shown over the game for a moment, `Delete` mutes it and `F12` saves a picture of the screen in
`~/Pictures/wintux`. These keys are not seen by the game. Other keys can be chosen in the menu **Shortcuts**, for all the
games, and are saved in `~/.config/wintux/shortcuts.conf`. The window has a menu, in English, Portuguese or Spanish, for these, the game and its disc, and
the games played last. Closing the window asks the game to close, so that it can save; closing it again ends the game
at once. When a game stops because of an error, its report is saved in `~/.local/state/wintux`, and the box that tells
of it can open that folder or copy the path of the report.

Games can have their disc: an `.iso` image, a `.bin` with its `.cue`, or a folder, in drive `D:`. With a `.cue`, its
music tracks are played too. Some games need small fixes, which are in the menu **Fixes** and saved for each game.

It runs on Wayland or X11, and needs PulseAudio or PipeWire for the sound and `kdialog` or `zenity` for its windows.
Music of MIDI files is played with a SoundFont bank: FluidR3 GM, from the package `fluid-soundfont-gm` (`soundfont-fluid`
in Arch), or any bank put in `~/.local/share/soundfonts/default.sf2`.

## Settings

`--save` writes `~/.config/wintux/games.conf`, which can also be edited. When a game ends, what was chosen in its
window is written there too: the full screen, the volume and the pointer. Each game has a section with the path of its
program:

    [/home/user/games/Game.exe]
    cd = /home/user/discs/Game.iso
    window = no
    volume = 27
    hide-pointer = yes

`hide-pointer`, also in the Screen menu, hides the pointer of the mouse over the game, for games that draw their own
on top of the one of the system.

What is asked in the command line wins over this file: `--window` is the opposite of `--full-screen`. Images are ISO 9660,
with or without the long names of Joliet; protected discs are not supported.

What a game keeps in the registry of Windows, such as its options and its players, is written beside its program, in
`wintux.reg`, in the format of the `.reg` files of Windows. The programs of a folder share it. If it is changed by hand
and can no longer be read, WinTux Layer says so and leaves it as it is.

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
- `assets`: what goes inside the executable: the letters of the menu, and its texts in `i18n`, one file for each
  language besides English, which is in the code.
- `crates/app`: the `wintux` executable.
- `crates/core`: logic without `unsafe` code and without access to the system.
- `docs`: the compatibility list.
- `screenshots`: the pictures of this file.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE). The letters of the menu are from [Spleen](https://github.com/fcambus/spleen), by
Frederic Cambus, with [its own license](assets/fonts/spleen-LICENSE.txt). The TrueType fonts that games ask for are
drawn with [Liberation Sans](https://github.com/liberationfonts/liberation-fonts), under the
[SIL Open Font License](assets/fonts/liberation-LICENSE.txt).

Copyright (C) 2026 Péricles S.
