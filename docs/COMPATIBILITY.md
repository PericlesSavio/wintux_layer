# Compatibility

Windows games tested with WinTux Layer. Last updated: 2026-12-22.

| Game | Year | Version | Status | Test | Date | Graphics | Sound | Input | Saves |
|---|---|---|---|---|---|---|---|---|---|
| Hexplore | 1998 | 0.1.0 | Playable, no bugs found | Quick | 2026-12-21 | DirectDraw, 640x480, 8 bits | DirectSound | Keyboard and mouse | Yes |
| StarCraft | 1998 | 0.1.0 | Playable, no bugs found | Quick | 2026-12-21 | DirectDraw, 640x480, 8 bits | DirectSound | Keyboard and mouse | Yes |
| BHunter | 1999 | 0.1.0 | Playable, minor bugs | Quick | 2026-12-21 | DirectDraw, 640x480, 16 bits, software 3D | DirectSound, CD music | DirectInput keyboard and mouse | Not tested |
| Age of Empires | 1997 | 0.2.0 | Playable, no bugs found | Quick | 2026-12-22 | DirectDraw, 800x600, 8 bits | DirectSound, MIDI music | Keyboard and mouse | Yes |
| Age of Empires: The Rise of Rome | 1998 | 0.2.0 | Playable, no bugs found | Quick | 2026-12-22 | DirectDraw, 800x600, 8 bits | DirectSound, MIDI music | Keyboard and mouse | Yes |
| Revenant (GOG) | 1999 | 0.2.0 | Playable, no bugs found | Quick | 2026-12-22 | DirectDraw, 640x480, 16 bits, software 3D, Smacker videos | DirectSound (Miles), music in Ogg Vorbis | Keyboard and mouse | Yes |
| Railroad Tycoon II | 1998 | 0.2.0 | Playable, no bugs found | Quick | 2026-12-22 | DirectDraw, 1024x768, 8 bits, Smacker videos | DirectSound | Keyboard and mouse | Yes |
| Take No Prisoners | 1997 | 0.2.0 | Playable, no bugs found | Quick | 2026-12-22 | DirectDraw, 640x480, 8 bits, AVI videos | DirectSound, CD and MIDI music | DirectInput keyboard, mouse | Yes |

**Saves**: *Yes*, saving and loading were tested. **Test**: *Quick*, a short session, so later parts of the game may
still have defects.

## Notes on the games

- **StarCraft**: needs its disc. The campaign editor does not open; multiplayer was not tested.
- **BHunter**: needs its disc as a `.cue` with its `.bin`, for its music, and the fix
  [Disc path in the registry](#disc-path-in-the-registry). Minor bug: at one spot, a wall jitters a few pixels while
  the car moves; the cause is not known yet.
- **Age of Empires**: needs its disc, tested as a `.cue` with its `.bin`, the fix
  [Disc path in the registry](#disc-path-in-the-registry), and to be [installed](#installed-games). Tested in Brazilian
  Portuguese: a match against the computer on a random map.
- **Age of Empires: The Rise of Rome**: the expansion, installed over Age of Empires and opened by `EMPIRESX.EXE`, with
  its own disc. The same notes apply, and it was tested in the same way.
- **Take No Prisoners**: its Brazilian Portuguese and English versions were tested, with the keyboard. The music of its
  disc needs the `.cue`. The mouse felt odd and was not tested properly.
- **Revenant**: the GOG version (1.22) works as it comes, with its music in Ogg Vorbis and its videos. The disc version,
  also with the patch 1.22, does not run: it is protected by SafeDisc.

## Disc path in the registry

Some games read the path of their disc in the registry, where their installer would have written it, and ask for the
disc even when it is in the drive. The fix **Disc path in the registry**, in the menu **Fixes**, gives it to them. It
turns on by itself when a game shows that it needs it. Needed by BHunter, Age of Empires and The Rise of Rome.

## Installed games

Age of Empires and The Rise of Rome must be installed: their installers give the files of the disc their long names,
such as `Sumeria Catapults.ai` for `SUMERI_1.AI`, or `languagex.dll` for `LANGUA_1.DLL`. Copied from the disc, Age of
Empires stops on "Starting new game...", and the expansion shows an empty message; WinTux Layer then says that the
folder was not installed. The installers do not run in WinTux Layer yet.
