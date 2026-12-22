# WinTux Layer

Runs 32-bit Windows games from the 95 to the XP era on Linux, one by one; 16-bit games of Windows 3.1 may come later.
Game code runs directly on the CPU; only the calls to Windows are implemented here. It is not an emulator and not a
general replacement for Wine.

**Status: first games.** Hexplore (1998), StarCraft (1998) and BHunter (1999) are playable with no bugs found. Expect any
other game to stop at something that is not implemented yet.
See the [compatibility list](docs/COMPATIBILITY.md).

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

While a game runs, `Alt+Enter` changes between the full screen and a window, `Ctrl+Alt+Up` and `Ctrl+Alt+Down` change the
volume and `Ctrl+Alt+M` mutes it. The window has a menu, in English, Portuguese or Spanish, for these, the game and its
disc.

Games can have their disc: an `.iso` image, a `.bin` with its `.cue`, or a folder, in drive `D:`. Its music tracks
are not played yet. Some games need small fixes, which are in the menu **Fixes** and saved for each game.

It runs on Wayland or X11, and needs PulseAudio or PipeWire for the sound and `kdialog` or `zenity` for its windows.

## Settings

`--save` writes `~/.config/wintux/games.conf`, which can also be edited. Each game has a section with the path of its
program:

    [/home/user/games/Game.exe]
    cd = /home/user/discs/Game.iso
    window = no
    volume = 27

What is asked in the command line wins over this file: `--window` is the opposite of `--full-screen`. Images are ISO 9660,
with or without the long names of Joliet; protected discs are not supported.

## Building

It will be released as an AppImage. For now, it is built from the source, with [rustup](https://rustup.rs), which
installs the pinned Rust version and its targets by itself.

    make build    # target/i586-unknown-linux-musl/release/wintux
    make check    # formatting, lints and tests

## Layout

- `assets`: what goes inside the executable: the letters of the menu, and its texts in `i18n`, one file for each
  language besides English, which is in the code.
- `crates/app`: the `wintux` executable.
- `crates/core`: logic without `unsafe` code and without access to the system.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE). The letters of the menu are from [Spleen](https://github.com/fcambus/spleen), by
Frederic Cambus, with [its own license](assets/fonts/spleen-LICENSE.txt).

Copyright (C) 2026 Péricles S.
