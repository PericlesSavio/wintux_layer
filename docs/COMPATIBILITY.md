# Compatibility

Windows games tested with WinTux Layer. Last updated: 2026-12-22.

| Game | Year | Version | Status | Test | Date | Graphics | Sound | Input | Saves |
|---|---|---|---|---|---|---|---|---|---|
| Hexplore | 1998 | 0.1.0 | Playable, no bugs found | Quick | 2026-12-21 | DirectDraw, 640x480, 8 bits | DirectSound | Keyboard and mouse | Saving and loading work |
| StarCraft | 1998 | 0.1.0 | Playable, no bugs found | Quick | 2026-12-21 | DirectDraw, 640x480, 8 bits | DirectSound | Keyboard and mouse | Saving and loading work |
| BHunter | 1999 | 0.1.0 | Playable, minor bugs | Quick | 2026-12-21 | DirectDraw, 640x480, 16 bits, software 3D | DirectSound, CD music | DirectInput keyboard and mouse | Not tested |
| Age of Empires | 1997 | 0.2.0 | Playable, no bugs found | Quick | 2026-12-22 | DirectDraw, 800x600, 8 bits | DirectSound, MIDI music | Keyboard and mouse | Saving and loading work |
| Age of Empires: The Rise of Rome | 1998 | 0.2.0 | Playable, no bugs found | Quick | 2026-12-22 | DirectDraw, 800x600, 8 bits | DirectSound, MIDI music | Keyboard and mouse | Saving and loading work |
| Revenant (GOG) | 1999 | 0.2.0 | Playable, no bugs found | Quick | 2026-12-22 | DirectDraw, 640x480, 16 bits, software 3D, Smacker videos | DirectSound (Miles), music in Ogg Vorbis | Keyboard and mouse | Saving and loading work |
| Railroad Tycoon II | 1998 | 0.2.0 | Playable, no bugs found | Quick | 2026-12-22 | DirectDraw, 1024x768, 8 bits, Smacker videos | DirectSound | Keyboard and mouse | Saving works |
| Take No Prisoners | 1997 | 0.2.0 | Playable, no bugs found | Quick | 2026-12-22 | DirectDraw, 640x480, 8 bits, AVI videos | DirectSound, CD and MIDI music | DirectInput keyboard, mouse | Saving and loading work |

**Saves** tells whether saving the game and loading it again were tested.

**Test** tells how much was played. *Quick*: a short session, so later parts of the game may still have defects.

**StarCraft** needs its disc: `wintux --cd DISC.ISO StarCraft.exe`. The campaign editor does not open, and multiplayer was not
tested.

**BHunter** needs its disc, a `.cue` with its `.bin`. Its installer would have written the path of the disc in the
registry: it needs the fix **Disc path in the registry** (see below). Its music is played
from the disc, so the `.cue` is needed for it. Minor bugs: at one spot, a wall jitters a little, its polygons jumping a few
pixels while the car moves. It is not known yet whether it comes from the software renderer of the game or from WinTux Layer.

**Age of Empires** needs its disc, a `.cue` with its `.bin`, and the fix **Disc path in the registry** (see below). Its
music is MIDI, played with a SoundFont bank of the system, such as FluidR3 GM. The game must be installed (see below):
its installer does not run yet in WinTux Layer. Tested in Portuguese of Brazil: a match on a random map, against the
computer.

**Age of Empires: The Rise of Rome** is the expansion: installed over Age of Empires, it is opened by `EMPIRESX.EXE`, with
its own disc. Tested in Portuguese of Brazil, with the game it expands as it was on its own disc: a match on a random
map, against the computer.

**Take No Prisoners** plays its videos and its music. With its disc, a `.cue` with its `.bin`, the music of the disc is
played too. Tested in Portuguese of Brazil and in English, with the keyboard. The mouse was not tested properly: playing
with it felt odd, and it is not known yet whether this comes from the game or from WinTux Layer. Its controls
use Ctrl and Alt, so pressing them with the down arrow or with M also changes the volume of WinTux Layer.

**Revenant** works in its version of GOG (1.22), the one that was tested. It plays the music of its disc from Ogg Vorbis
files, with its own `_inmm.dll` and the libraries of Vorbis in its folder, and its videos from `Disk2`, without changes
to its `Revenant.ini`. The menu, the start of a game, the sound, the music, the videos, saving and loading were tested.
The version of the disc, also with the official patch 1.22, does not run: its program is protected by SafeDisc, which
needs a driver of Windows and the original disc.

## Disc path in the registry

Some games do not look for their disc in the drive: they read its path in the registry, where their installer would
have written it. Without it they ask for the disc even when one is chosen. The fix **Disc path in the registry**, in the
**CD** menu, gives them the path of the disc. It turns on by itself when a game shows that it needs it; when it does not,
turn it on in the menu.

Games that need it:

| Game | Disc |
|---|---|
| BHunter | Its `.cue` with its `.bin` |
| Age of Empires | Its `.cue` with its `.bin` |
| Age of Empires: The Rise of Rome | Its `.bin`, or its `.cue` with its `.bin` |

## Installed games

The files on the disc of **Age of Empires** have short names, such as `SUMERI_1.AI`, and its installer copies them with
their long names, such as `Sumeria Catapults.ai`. Copied from the disc without the installer, the game stops for good
on "Starting new game...", when it looks for the files of the players of the computer. WinTux Layer then tells that the
folder was copied from the disc without the installer, in the terminal and in a box on the screen.

The disc of **The Rise of Rome** is the same: its installer also gives the files their long names, and copies
`LANGUA_1.DLL` as `languagex.dll`, the texts of the expansion. Without that file, the expansion shows an empty message
and ends.
