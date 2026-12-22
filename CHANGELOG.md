# Changelog

## 0.1.0 - 2026-12-21

- Workspace with the executable and the logic crate, pinned Rust version, lints and `make check`.
- `wintux --version` and `wintux --help`.
- `wintux --check GAME.EXE`: lists the functions that a 32-bit program, and the DLLs in its folder, take from Windows.
- `wintux GAME.EXE`: loads and runs a 32-bit program and the DLLs in its folder, which are moved when their address is
  in use. A function that is not implemented yet ends the program, by name, only if it is called.
- The game is in a window, whose size can be changed. `--full-screen` changes that, `--window` is the opposite, and
  `--save` keeps either of them for the game.
- `wintux` alone opens a window where a game is chosen.
- Only 32-bit Windows programs are opened. For MS-DOS, 16-bit, 64-bit, .NET and other files, a warning says what the file
  is.
- `wintux --volume PERCENT GAME.EXE`: plays with a part of the volume, from 0 to 100. `--mute` is the same as 0.
- While a game runs, `Ctrl+Alt+Up`, `Ctrl+Alt+Down` and `Ctrl+Alt+M` change its volume, and `Alt+Enter` changes between
  the full screen and a window.
- The sound of the game can be muted from the task bar of KDE, as the one of other programs.
- A menu in the window, in English, Portuguese and Spanish: open another game, restart it, save the options, quit;
  its CD, which tells the disc in use and changes it for an image or a folder; sound; full screen; about.
- The boxes of a game that speak of its disc have a button to change it, after which the game tries again.
- The fix of the disc path in the registry turns on by itself when a game shows that it needs it.
- The menu Fixes, with options for some games, saved for each one. The first one gives the path of the disc to games
  that look for it in the registry, where their installer would have written it.
- A message that a game repeats is told once, with a count, in the terminal and in the report. Before, a game that
  asked for its disc in a loop filled the memory.
- Messages (`MessageBoxA`) and simple dialog boxes (`DialogBoxParamA`) of the game are shown with their texts and
  buttons, which are in the language of the menu for messages. A disc chosen while the
  game waits in one goes in its drive without starting the game again.
- Discs may also be `.bin` images, alone or through their `.cue` sheet. Only the data track is read.
- The texts in Portuguese and Spanish are in `assets/i18n`, one file for each language.
- When a game stops because of an error, its report is saved in `~/.local/state/wintux/` and, in a window, a message
  says why and where.
- The options may come before or after the game. What comes after `--` is always for the game.
- `wintux --report GAME.EXE`: at the end, tells why the program ended, what is in memory, what it did not find and its
  last calls to Windows.
- `wintux --cd DISC GAME.EXE`: gives the game an image `.iso` or a folder as its disc, in drive `D:`, where nothing can
  be changed. With `--save`, the game always has it: it is written in `~/.config/wintux/games.conf`.
- First games: Hexplore (1998), StarCraft (1998) and BHunter (1999). See `docs/COMPATIBILITY.md`.
- For BHunter: DirectInput keyboard and mouse, `IDirectDraw2`, 16-bit depth surfaces, the list of drawing devices,
  `MapVirtualKeyA`, `InitCommonControls`, the COM start and stop, the joystick (always unplugged), `TerminateThread`,
  which ends the thread at its next wait, and `TerminateProcess`.
- 104 functions of `kernel32`: command line, folders, files, drives, search, memory in pages and in blocks, DLLs,
  resources, threads, events, mutexes, critical sections, exceptions, text, date and time.
- Windows, messages, timers, shortcuts, typed text, keyboard and mouse: 52 functions of `user32`.
- The parts of `crtdll`, `version` and `gdi32` that these games use.
- The registry, in memory only: it starts empty and is not saved.
- DirectDraw 1 in 8 and 16 bits, shown in a window of Wayland or X11.
- DirectSound 1 and the multimedia timers. The sound goes to PulseAudio or PipeWire; without them, the game runs in
  silence.
- `wintux --capture SECONDS FILE.PNG GAME.EXE`: runs without a screen and saves what the game was showing, or what it
  played when the file is a `.wav`. `--input` presses keys and moves the mouse at given times.
- The game sees its own folder as drive `C:`, upper and lower case are the same, and no path leaves it.
- Faults of the processor reach the handlers of the program, as in Windows. When none wants them, `wintux` tells what
  happened and where.
