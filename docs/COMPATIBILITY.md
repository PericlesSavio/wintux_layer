# Compatibility

Windows games tested with WinTux Layer. Last updated: 2026-12-21.

| Game | Year | Version | Status | Test | Date | Graphics | Sound | Input |
|---|---|---|---|---|---|---|---|---|
| Hexplore | 1998 | 0.1.0 | Playable, no bugs found | Quick | 2026-12-21 | DirectDraw, 640x480, 8 bits | DirectSound | Keyboard and mouse |
| StarCraft | 1998 | 0.1.0 | Playable, no bugs found | Quick | 2026-12-21 | DirectDraw, 640x480, 8 bits | DirectSound | Keyboard and mouse |
| BHunter | 1999 | 0.1.0 | Playable, no bugs found | Played | 2026-12-21 | DirectDraw, 640x480, 16 bits, software 3D | DirectSound, no CD music | DirectInput keyboard and mouse |

**Test** tells how much was played. *Quick*: a short session, so later parts of the game may still have defects. *Played*:
played for a while without finishing it.

**StarCraft** needs its disc: `wintux --cd DISC.ISO StarCraft.exe`. The campaign editor does not open, and multiplayer was not
tested.

**BHunter** needs its disc, a `.cue` with its `.bin`. Its installer would have written the path of the disc in the
registry: the fix **Disc path in the registry** does that, and turns on by itself the first time. The music of the disc
is not played yet, so the game says in its corner that the CD has a problem; it plays anyway.
