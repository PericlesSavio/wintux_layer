# WinTux Layer

Runs Windows games from 3.x to the XP era, of 16 and 32 bits, on Linux. The code of the game runs directly on the CPU;
WinTux Layer implements only its calls to Windows. It is not an emulator, and not a replacement for Wine.

![BHunter (1999) running in a window of WinTux Layer, with its menu bar](screenshots/bhunter.png)

![The window without a game, with the games that were already played](screenshots/grid.png)

## Compatibility

**55 games are playable, 10 of them of Windows 3.x: see the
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

    wintux                                       # opens a window with your games, where one is chosen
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

- The menu, in English, Portuguese or Spanish, opens a game, chooses its disc, and changes the sound and the screen.
  When the game has a menu of its own, it is in a second bar, below that one, as in Windows 98: `Alt` opens it too.
  **Settings...** has all that can be changed, for this game or for all of them. **Close the game** returns to the
  games. What needs a game that runs is gray without one.
- Without a game, the window shows the ones that were already played, with their icons, the last ones first. A click or
  the arrows choose one, two clicks or Enter open it, and the right button has its menu, which also renames it, as F2
  does, and tells its properties, with for how long it was played. A name is only for WinTux Layer: the folder of the
  game stays as it is. **Take out of the grid** also deletes the profile of the game, and never its files.
- An installer of GOG made with Inno Setup 5 can be opened as a game: the window asks first, installs the game beside it
  or in another folder, and puts it in the grid. See [Installed games](docs/COMPATIBILITY.md#installed-games).
- Shortcuts, which the game does not see: `Alt+Enter` full screen, `PageUp` and `PageDown` volume, `Delete` mute, `F12`
  a picture of the screen, in the folder `wintux` of your pictures. Other keys can be chosen in the settings.
- Closing the window asks the game to close, so that it can save; closing it again ends it at once.
- When a game stops because of an error, a box says where its report was saved, in `~/.local/state/wintux`. If the game
  hides an error and goes on, the report is saved when it is closed, and only the terminal tells it. The report has the
  last things that the game did, the names of the files that it opened and small parts of its memory, and it stays in
  your computer: read it before you send it to someone.

### Controllers

Any controller that Linux knows works, in one of two ways, chosen for each game in **Game > Settings...**, page
**Controller**:

- **Joystick**: the game sees a joystick of its time, with two sticks, a cross and 12 buttons. It is for the games that
  read joysticks by the first functions of Windows (`joyGetPos`). The ones that use DirectInput for it do not see it
  yet. Connect it before the game starts: many games only look for one then, and some have to be told to use it, in
  their options. A game that does not ask for the cross gets it as the first stick.
- **Keyboard and mouse**: it is for all the others. The cross, the first stick and each button press the keys that you
  choose, and the triggers are the buttons of the mouse. The second stick moves the mouse, as fast as you choose, or has
  keys too.

With **Off**, the game does not see it. Each game wants its buttons and keys in another order: in the same page, click
one, in the picture of the controller or beside it, and press the button, or the key, that you want for it. A button can
press two keys together, such as Ctrl and S: hold the first one and press the second. The cross and the sticks have
their own keys. All of this is part of the profile of the game.

### Discs

The disc of a game is in drive `D:`: an `.iso`, a `.bin`, a `.cue` with its files, or a folder. Only a `.cue` has the
music tracks of the disc. Protected discs are not supported.

### Network and the pretend room

There is no network: games are played alone, and multiplayer does not work. But some games of the time prepare a room
of DirectPlay, the part of DirectX for multiplayer, even for one player. Without it, their menu opens, but no match
starts. Icewind Dale is one of them.

For these games, WinTux Layer pretends that there is a room. When the game asks for a connection to nobody, the answer
is yes, and it goes on with its only player. Nothing leaves the computer: no connection is opened. A real one, such as
TCP/IP or a modem, is refused, and the user is told that there is no network. It works by itself, with nothing to turn
on.

### Requirements

Wayland or X11, PulseAudio or PipeWire, and `kdialog` or `zenity` for the boxes. MIDI music needs a SoundFont bank:
FluidR3 GM, from the package `fluid-soundfont-gm` (`soundfont-fluid` in Arch), or any bank in
`~/.local/share/soundfonts/default.sf2`.

### Games of Windows 3.x

`wintux JEZZBALL.EXE` opens a 16-bit game. This is experimental: the games that were tested are in the
[list](docs/COMPATIBILITY.md), and only Civilization was tested with its saves. It needs a kernel that runs 16-bit code.
A 32-bit game that starts a 16-bit program goes on without it.

The game is inside the window of WinTux Layer, on a desktop of 640x480. Without **Windows 3.x games in this window**,
in the menu **Game** or in the settings, each window of the game is a window of the desktop, as on Windows 3.1, with
X11 or XWayland; the change is for the next time that a game opens. In both cases, when a game that was chosen in the
window ends, the window comes back to choose another one.

With `--cd`, the drive `D:` of these games is a folder: the one that is given or, for an image, the one that has it. The
files of the disc have to be in that folder too, as from the image only the music and the name of the disc are read.

A screen saver of Windows 3.x (`.SCR`) opens in a window too, and only ends when the window is closed. Its first picture
stays for 5 seconds, and Space skips the scene: the picture stops until the next one is ready. In the only one that was
tested, [Johnny Castaway](docs/COMPATIBILITY.md#notes-on-the-games), the next scene sometimes does not come.

`--report` and `--capture` with a `.wav` do not work with these games. `--window` and `--full-screen` only work when
they are inside the window.

## Settings

Each game has its profile: its name, the disc, the volume, the screen, the pointer, whether its speed is shown, the
controller and the fixes. It is saved when the game ends, or by **Save the profile of the game** and `--save`. In the
grid, the menus change the profile of the game that is chosen or, without one, what new games start with. **Delete the
profile of the game** returns it to that, and keeps its name. The profiles are in `~/.config/wintux/games.conf`, which
can be edited:

    [new games]
    volume = 50

    [/home/user/games/Game.exe]
    name = The Game
    cd = /home/user/discs/Game.iso
    window = no
    volume = 27
    hide-pointer = yes
    show-performance = yes
    controller = keyboard
    controller-buttons = X A B Y LB RB Back Start L3 R3 LT RT
    controller-keys = enter esc space ctrl shift tab i f1 m middle right left up down left-arrow right-arrow w s a ctrl+d
    controller-mouse = 100

`hide-pointer` hides the pointer of the system over games that draw their own. `show-performance` shows at the top of
the game how many pictures it shows in a second, how much of one core of the processor it takes (100% is a whole core)
and its memory. The command line wins over this file, and the profile of a game over `[new games]`.

`controller` is `joystick`, `keyboard` or `no`. `controller-buttons` has the button of the controller that is each one
of the joystick, from the first to the twelfth. `controller-keys` has the key of each button, in the order A, B, X, Y,
LB, RB, Back, Start, L3, R3, LT and RT, and then of the cross, of the first stick and of the second: up, down, left and
right. A stick without them has the ones of the cross. Two keys together have a `+` between them. There, `left`, `right`
and `middle` are the buttons of the mouse. `controller-mouse` is how fast the second stick moves it, in percent, or `no`
for the stick to press its keys.

`inside = no`, in the section `[windows-3.x]`, is that choice for all the games of Windows 3.x.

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
- `crates/win16`: the 16-bit programs. It only shares the readers of films and music of `core`.
- `crates/core`: logic without `unsafe` code and without access to the system.
- `docs`: the compatibility list.
- `screenshots`: the pictures of this file.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE). The letters of the menu, and the smallest ones of games, are from
[Spleen](https://github.com/fcambus/spleen), by Frederic Cambus, with [its own
license](assets/fonts/spleen-LICENSE.txt). The TrueType fonts that games ask for, and do not bring, are drawn with
[Liberation Sans](https://github.com/liberationfonts/liberation-fonts), under the [SIL Open Font
License](assets/fonts/liberation-LICENSE.txt). The tables of Windows Media Video 9, VP3, Indeo 3,
Indeo 4 and TrueMotion 1 are from [FFmpeg](https://ffmpeg.org), under the LGPL, version 2.1 or later.

The letters of the 16-bit programs, and of the menus and boxes of the others, are from the X.Org Helvetica, with
[its own license](assets/fonts/helvetica-LICENSE.txt). The reader of help files is adapted from
[Mullion](https://github.com/MullionOS/mullion), under the [MIT license](crates/win16/src/help-LICENSE.txt).

Copyright (C) 2026 Péricles S.
