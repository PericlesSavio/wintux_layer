# Changelog

## 0.7.1 - 2026-12-31

- The report of any error tells more, with no need of `--report`: the registers and the functions that the game was in,
  the memory around them, the last 200 calls to Windows, the last files that it opened, the errors that it handled by
  itself before, for how long it ran, the memory that it used and its options. Addresses come with the file of the game
  that they are in. Before, most of this was only there if the stack was damaged or with `--report`.
- A game may hide its own error and stop halfway, with no message. Its report is now saved when it is closed, and tells
  where that was.
- Revenant: loading a game during a fight, or right after dying, no longer stops for ever at the box "please wait".
- Games of Windows 3.x that only take their first step after a message of Windows, such as SkiFree, no longer stay empty
  until a key or the mouse.
- SkiFree and 3D Pinball: Space Cadet are playable.
- The menu of a game, such as **Game** and **Options** of 3D Pinball, is shown in a bar below the one of WinTux Layer.
  It looks as in Windows 98, and also opens with `Alt` or `F10`, and with `Alt` and the letter that has a line below.
  The game waits while it is open, as in Windows. There is no bar in the full screen, nor over what DirectDraw shows.
- The boxes of a game that draws with GDI, such as the controls and the high scores of 3D Pinball, are shown over its
  picture as in Windows 98, with their own lists, fields and buttons, and can be moved by the title. The boxes that ask
  for a disc are still of the desktop, with the button that changes it.
- "MS Sans Serif", the font of the boxes of Windows, is drawn with Helvetica made of dots, as it was, and no longer with
  Liberation Sans. `DrawText` draws the line under the letter that a `&` marks.
- **Properties**, in the grid, tells for how long the game was played, from this version on. It is kept in
  `~/.local/state/wintux/time-played`, by the path of the game.
- `Esc` in a box with three buttons chooses the one that cancels, wherever it is.
- Programs that came with Windows itself, such as 3D Pinball, find what they ask of its C library (`msvcrt.dll`): how a
  program starts, and the `__try` of C.
- Pictures whose colors are numbers of the palette of the program are no longer black on a screen without a palette.
- A screen of 256 colors that is not of DirectDraw gets the colors of the palette of the program.
- A program is told that there is a device for `waveOut`, may have a window told when a block ends, and may pause it.
- Valhalla Chronicles shows its opening film, which was skipped. Esc skips it.
- The commands of MCI open a song or a sound given in the place of the kind of device.
- In the boxes with lists, each title is with its own list when it is at its left, and texts side by side are shown as a
  table. A box with several fields asks for the one that the program shows.

## 0.7.0 - 2026-12-30

- Games whose windows are the ones of Windows, with boxes that they draw by themselves, are shown: windows with frames,
  one over the other, that are moved, and buttons, texts, lists, boxes to write in and boxes with choices. Only a game
  with a library that has boxes with no title and with such buttons is opened in this way: the others go on as before.
- The boxes of Windows for texts with fonts and colors (`RICHEDIT`) show their text, to be read.
- The cursors that a game has in files of two colors are shown. The ones that move stay still.
- Programs can ask about the shape and the measures of the letters of a TrueType font (`GetGlyphOutline`).
- Pictures packed in runs of the same color, in the resources of a program, are read.
- Films in Indeo 4 are shown, by Video for Windows, by the commands of MCI and by DirectShow. A game may also ask those
  commands for the window of a film and its size.
- Sounds in files `.wav` are played by the commands of MCI, several at the same time.
- Outpost 2: Divided Destiny is playable, with its films and its music.
- The Reap no longer runs three times too fast during the missions.
- Games of Windows 3.x (16 bits) open too, inside the window of WinTux Layer or, without **Windows 3.x games in this
  window** in the menu **Game** or in the settings, with each of their windows on the desktop. When such a game ends,
  the window where it was chosen comes back. Castle of the Winds, Indiana Jones and his Desktop Adventures,
  JezzBall, Sid Meier's Civilization for Windows, Sid Meier's Colonization, SimAnt, SimCity for Windows, SimFarm and
  SimTower are the first ones, and the icons of such games are in the grid. This is experimental.
- `--cd` works with the games of Windows 3.x too, with the music of the disc: the image has to be in a folder with the
  files of the disc.
- Screen savers of Windows 3.x (`.SCR`) open in a window. Their first picture stays for 5 seconds, as it was only there
  while the disk was read, and Space skips a scene. Johnny Castaway was tested: after some skips, its next scene may not
  come.
- What 16-bit programs draw with a clipping region takes less time.
- The segments of 16-bit programs take few calls of `modify_ldt`: one that is already right is not written again, and
  freed selectors are reused before new ones. `--check` makes none.

## 0.6.0 - 2026-12-29

- Direct3D of DirectX 5, with its devices, textures and states.
- Blaze & Blade: Eternal Quest and Return to Krondor are playable.
- BHunter finds that Direct3D and draws with it: its textures are smooth, what is transparent is mixed, and a wall that
  jittered while the car moved does not any more.
- Dialog boxes of the game with lists, such as the ones that choose the size of the screen, are shown in the window
  itself, with the keyboard and the mouse. Before, their lists were not shown.
- The depths of a scene can be cleared by a copy (`DDBLT_DEPTHFILL`), and a surface may be made with the color that is
  not drawn.
- Programs may take the messages of a dialog box, and make one from their memory that stays open
  (`CreateDialogIndirectParam`), as the ones made with MFC do.
- The thread that calls the timers of the game has the variables of each thread, which some libraries need.
- A window that is asked to close again while it closes only closes once. Before, the program ended with its stack full.
- `SubtractRect` exists.
- A path of an installation that is not there, such as `C:\GOG Games\...` in the settings of a game, is looked for in
  the folder of the game.
- Fonts of symbols for Windows show their letters, and a text in the middle that is only measured keeps its left side:
  its first letters were cut.
- **Show FPS and resources**, in the settings, shows over the game its pictures per second, and the processor and
  the memory that it takes (`show-performance` in `games.conf`).
- Lines along a row are drawn at once, and not point by point: a game that tells the depth of its pictures with them
  goes from 15 to 55 pictures per second.
- The picture behind a screen in the memory of the computer stays after it is shown: a game that only corrects what
  changes left marks of its pointer.
- A thread that is suspended again while it wakes stays suspended. Before, it could go on, mostly with the processor
  busy, and change what the other thread was using: the library of sound of some games does it many times each second.
- A game that is asked to play with others tells that there is no network, instead of doing nothing or ending with an
  error: Revenant did, as it needs at least one way to connect. TCP/IP is now told to the games, and refused when used.
- Controllers work, whatever they are, as chosen for each game in its settings: as a joystick, in the games that read
  one by the first functions of Windows (`joyGetPos`, `joyGetPosEx` and `joySetCapture`), or as the keyboard and the
  mouse, in any game. The buttons and the keys can be changed, the cross and the stick have their own, and a button may
  press two keys together. The second stick moves the mouse, as fast as it is chosen, or has keys (`controller`,
  `controller-buttons`, `controller-keys` and `controller-mouse` in `games.conf`).
- **Settings...**, in the menu **Game** and in the one of each game of the grid, opens a box with all that can be
  changed, in pages, which says whether it is for this game or for all of them, and can be canceled. The menus
  **Fixes** and **Shortcuts** are now pages of it, and what was chosen in **Screen** too.
- The report of a program whose stack is full or damaged has its registers and the functions that it was in.
- Drawings can leave places out, move their origins, and be read with fewer colors than they have.
- The converters of sound are listed to the game, `GetFullPathName` accepts `*.*`, and functions that programs made with
  MFC ask for exist.
- The compatibility list has 62 more games that are not supported yet, and not the 20 that Proton already runs.

## 0.5.0 - 2026-12-28

- Without a game, the window shows the games that were already played, with their icons, instead of a black screen.
  There, each one is opened, has its profile changed or deleted, is renamed, tells its properties, or is
  taken out of the grid, which also deletes its profile.
- The menu is always complete. What needs a game that runs is gray without one.
- A name is changed in the window itself, with the keyboard or the mouse, and has up to three lines under its icon.
- A game of MS-DOS is refused with a message that says so, also after its installer ran.
- **Close the game** ends the game and returns to that window. The games played last are not in the menu any more: they
  are the first ones in the window.
- **Save options** is now **Save the profile of the game**, and there is **Delete the profile of the game**.
- The volume, the full screen and the pointer that new games start with can be chosen, in the menu without a game.
- Direct3D of DirectX 6 places the corners that a game gives in its own world, cuts what is behind the eye, and lights
  them with materials and lights: points, cones and from one side.
- Games are told that there is a card for Direct3D, and what it can do. With `Software3D=No` in its `Revenant.ini`,
  Revenant uses it: the flames of the candles have no black box behind them, and "Use Enhanced 3D Lighting" can be
  chosen in its options.
- Small letters of TrueType fonts, such as the ones that games ask for as Arial and Tahoma, are even and whole: the
  programs inside the fonts, which fit the strokes to the dots at each size, are run. Texts may be a little wider or
  narrower than before, as in Windows.
- Anachronox, in its version of GOG, and Mayday: Conflict Earth are playable.
- OpenGL 1.1 exists (`opengl32.dll`), drawn by the processor: matrices, textures, depth, mixed colors, fog, corners from
  arrays and reading the screen. Lights, lists and places in textures that are made by OpenGL are not there yet: a
  function that is missing ends the program with its name, but only when it is called.
- Drawing in 3D takes less time: it uses SSE2, where the computer has it, and textures alone, layers of light and fog
  have quicker ways.
- Two triangles that share a side leave no line between them when the side goes far out of the screen.
- Programs may write over the first bytes of a function of Windows, to be called in its place, as some patches do.
- Installers made with Inno Setup 5, tested with the ones of Anachronox and Caesar II (GOG), are opened as a game is:
  the window asks first, installs beside the installer or in another folder that is chosen, without the windows of the
  installer, which are not drawn, and puts the game in the grid. They also run from a terminal, when they are asked to
  show nothing (`/VERYSILENT`).
- A program can start another one, and wait for its end (`CreateProcess`, `WinExec`). The other one runs in a `wintux`
  of its own, with the same `C:`, and is not one more game of the window.
- The videos of Duck TrueMotion 1 of 16 bits (`DUCK` and `PVEZ`) are shown, without the codec that came with the game.
- DLLs are also looked for in `C:\WINDOWS\SYSTEM`, where installers put the ones that games share.
- Texts with tabs are drawn (`TabbedTextOut`), and the mixer tells its details (`mixerGetDevCaps`).
- The music of the disc says which format of times is in use.
- An exception that a program made with Delphi raises again does not go back to handlers that already ended.
- Programs that ask for a later Windows than the 98 are told that this is Windows XP.
- The lists of Windows, alone or in a box, keep their texts and which one is chosen. They are not drawn.
- The texts of 16 bits (`W`) are accepted by more than 80 other functions. The ones that convert texts know UTF-8 and
  the code page 1250, the one of Central Europe.
- Programs can draw in bitmaps of 2 and 16 colors in their own memory.
- A window whose procedure was in a library that is gone does not stop the program.

## 0.4.3 - 2026-12-27

- Revenant shows the descriptions of the items, which were empty: `DrawText` cut its text in the wrong place when the
  origin of the drawings was moved, and `DrawTextEx` did not say how much of the text fits.
- `DrawText` keeps the spaces between words, does not count a last empty line, and with `DT_EDITCONTROL` breaks long
  words and shows no line in part, as Windows does.
- Alter A.I.L.A., made with RPG Maker 2003, is playable, also in a window (F4 and F5). About thirty functions that it
  asks for exist now, such as `GetScrollInfo`, `GetSystemMenu`, `InterlockedCompareExchange`, `LoadLibraryExA`,
  `WindowFromPoint` and `GetClassInfoA` for the classes of the game itself.
- Space Funeral, made with a later version of RPG Maker 2003, is playable.
- `GetObjectA` describes the points of a bitmap (`DIBSECTION`), palettes and the fonts of Windows.
- Small Japanese fonts, 6 by 12 points, have letters of their own size, instead of larger ones with lines missing.
- When a window that has the keyboard is hidden or closed, the one around it receives the keyboard.
- A game that uses DirectDraw only in the full screen draws in its window, as in Windows, whether it starts there or
  leaves the full screen. The room for the edges of its window is not shown.
- Music of DirectShow plays at other speeds (`IMediaPosition`) and tells a window when it ends (`SetNotifyWindow`), as
  the later version of RPG Maker 2003 needs for its MP3.
- Games may bring fonts made of dots (`.fon`, with letters of FNT 2.0 and 3.0), and use fonts from their memory
  (`AddFontMemResourceEx`).
- `msvcrt.dll` has the functions that DLLs made with MinGW ask for, such as `_controlfp`, `fgets` and `setlocale`.
- `keybd_event` presses keys. Colors by their number in a palette, such as `clNone` of Delphi, are right on screens of
  16 bits or more.
- The compatibility list says how many functions of Windows each game needs, and how many are missing.
- The compatibility list has the first games that are not supported yet: Anachronox, Anito, Arcanum, Arx Fatalis,
  Dark Reign, Diablo, Diablo II, the five Dungeon Siege, Earth 2150, Earth 2160, Fallout, Fallout 2, Freedom Force,
  KKND Xtreme, Kult, Lionheart, Morrowind, Omikron, Prince of Qin, SpellForce, System Shock 2, The Temple of Elemental
  Evil, the two Vampire: The Masquerade, Wizardry 8 and Wizards & Warriors.

## 0.4.2 - 2026-12-26

- Hazard is playable, and closes without an error: `CloseWindow` was missing.
- Icewind Dale is playable, alone. It needs its DVD.
- Critical sections work at any address, for games that pack their structures, and `EqualRect` and `OpenIcon` exist.
- Programs send messages to windows of other threads, which end together with their thread.
- `Blt` turns pictures around, from left to right and upside down.
- Games that prepare DirectPlay even for one player can start a match, connected to nobody. There is still no network:
  the README explains it.
- Nine small functions that StarCraft may call exist, with the same answers as Wine: `strtol`, `strtoul`, `strpbrk`,
  `wcslen`, `vsprintf`, `RegDeleteValueA`, `RectInRegion`, `GetCurrentObject` and `GetWindowTextLengthA`.
- `FormatMessageA` gives the text of an error, in English, and fills in the models of the program. StarCraft, Take No
  Prisoners and Enemy Infestation may ask for it when something fails.
- The help of the program leads to the list of the tested games, instead of saying that very few run.
- The compatibility list says what its columns mean and how Total Annihilation must be installed, has the notes in the
  order of its table, and the concessions and the tests that were missing.

## 0.4.1 - 2026-12-25

- Dark Colony is playable, with its videos. Its music needs its disc.
- King's Quest: Mask of Eternity is playable, without its films, which are in Indeo 5.
- Total Annihilation is playable, with its two expansions.
- Games find the version of DirectX in the registry, as in Windows: Total Annihilation does not warn about it any more.
- The music of the disc, asked with text, tells the kind of a track, where it starts and which one is playing.
- Programs hear of the keys and of the mouse by hooks (`SetWindowsHookExA`), and may write a file by its memory
  (`CreateFileMappingA` with `PAGE_READWRITE`), as some games do to save.
- A window with a frame is never larger than the screen, as in Windows.
- The warning about a folder copied from the disc does not appear for names such as `TAP_00.KQS`.
- The cursor of the games that use the mouse by DirectInput stays where the pointer is: Dark Colony, Nox, Outlive,
  Valhalla Chronicles, Arcturus, Eryner, and Magic & Mayhem among them. It used to keep a distance from it, and part of
  the screen could be out of reach.
- The cursor of NightStone goes as far as the mouse, instead of 1.5 to 3 times farther.
- Legend of the Ancient Dragon shows its films without a `wintux.reg` beside it.
- Outlive runs without a `wintux.reg` written by hand: its key is asked for the first time that it runs.
- A message about a "CD-Key" does not offer to change the disc.

## 0.4.0 - 2026-12-24

- Restricted Area (ReBuild 1.13) is playable, with its films, and Outlive too. Both are played alone: there is no
  network.
- NightStone is playable, without its opening films, which are in MPEG-1.
- Broken Sword, Warrior Dragon, The Broken Land and Enemy Infestation are playable.
- Akuma: Demon Spawn is playable, without its films, which another program plays. Its music needs its disc.
- Rising Lands, Atria II and Eryner are playable, with their films. Their music needs their discs, as a `.cue`.
- Magic & Mayhem is playable, without the two films of its opening, which are in Indeo 4.
- DirectDraw 7, DirectDraw made by COM, and `DirectInputCreateEx`.
- DirectSound tells the game when a sound passes a place or stops (`IDirectSoundNotify`).
- MD5 and RC4 of CryptoAPI, by which some games keep their key in the registry.
- DirectPlay answers that there is no session, instead of stopping, to games that use it with one player.
- Direct3D 7 draws, by the same way as the one of DirectX 6.
- Surfaces of the first DirectDraw can be used as the ones of DirectX 2, 5 and 6, and keep data for the game.
- Objects of DirectSound with a place in space are accepted. The place does not change the sound yet.
- Programs have their variables of each thread from the start (`__declspec(thread)`).
- Films in Microsoft Video 1 of 16 bits are shown, and their frames come in 16 bits when the game does not say.
- Films in Indeo 3 are shown, by Video for Windows, by the commands of MCI and by DirectShow.
- `sndPlaySound`, sounds and images read from the memory of the game, bitmaps from files, and the names of keys.
- A DLL that loads another one while it starts no longer makes others start twice.
- The libraries of C of the time can go into a folder: they keep the one of each drive as `=C:`, which was refused.
- DirectDraw has screens of 32 bits, and gives the buffers of a screen for Direct3D to games that ask for them so.
- DirectShow plays films with plain sound, and shows their picture when it is in VP3.
- Empty frames of a video, which repeat the one before, count, so that the picture stays with the sound.
- `crtdll.dll` has the functions of `msvcrt.dll`, the dates in the time of the user and files by number.
- Memory without a file, with or without a name, can be shared (`CreateFileMapping`).
- Films in Cinepak are played by the commands of MCI and by DirectShow, with sound in ADPCM too. MCI also opens them by
  the name of their player, `AVIVideo`, says how far they are and tells the game when they end.
- Games can ask for the length of the music of the disc in milliseconds. Before, some started it again without end.
- Ending a timer waits for its function, if it is running: The Broken Land could stop by using a sound already freed.
- Asking for the state of the drive of music before opening it is answered, as in Windows: Atria II never played its
  music without that. Games that open the mixer of the sound card without asking whether there is one find one, with
  no volumes to change.

## 0.3.0 - 2026-12-23

- Starships Unlimited v3 is playable.
- Valhalla Chronicles is playable, without its opening film.
- The Reap is playable.
- Syndicate 2049 is playable, without the logo in video of its opening.
- Eternal Daughter and Noitu Love are playable.
- Icarus is playable. Its music needs its second disc, as a `.cue` with its `.bin`.
- Legend of the Ancient Dragon is playable, with the registry of its installer in a file beside it.
- Ancient Evil is playable, without its films, which are in Indeo 5. Its music needs its disc, as a
  `.cue` with its `.bin`.
- Nox is playable, alone: there is no network.
- Arcturus is playable, with its disc and without its films, which are in Indeo 5.
- MetalHeart is playable, with its films.
- Direct3D draws: triangles, lines and points that the game already placed on the screen (DirectX 6), with textures,
  depth, transparency and fog. It is done by the processor, by up to eight of its cores at once.
- The mouse is no longer lost, in games that read it by DirectInput, when it moved before the game started to read it.
- The mouse can be read as a list of what it did, by DirectInput, as the keyboard already was.
- Games that wait for DirectInput to tell them that the mouse moved, or that make DirectSound by COM, work.
- Games that ask how long every track of a disc is, the data too, play its music.
- In a window, the mouse of games that take it to a place now and then is no longer kept away from the pointer.
- Videos in Cinepak are shown, the codec of most videos of the time, and `wvsprintfA` writes texts.
- Games that draw their windows without DirectDraw show them, and one with a single small window fills the screen,
  without the empty desktop around it.
- `msvcrt.dll`, the C library of Windows 98, for the games that count on the one of Windows. The file that comes with a
  game is used when there is one.
- Boxes of the desktop for what games ask of Windows: a menu that opens over the game, a line of text, a file or a
  color. A file has to be in the folder of the game.
- `msacm32.dll` turns compressed sounds (MS ADPCM and IMA ADPCM) into plain ones.
- The mathematics of games that lower the precision of the processor is right: a result could be lost before it reached
  the game.
- Music in MP3 files is played, in games that use DirectShow.
- Games in which a thread waits for what another one keeps taking no longer stop: the threads have critical sections
  and mutexes in the order in which they came.
- Games write with the fonts that they bring, and draw in memory before they show it.
- Programs made for Windows XP, whose texts have 16 bits, find their functions, and DirectInput 8 and DirectSound 8.
- Direct3D 8 draws what the game already placed on the screen, in 16 and 32 bits, and DirectDraw has modes of 32 bits.
- Programs made with Visual C++ 2003 or later are told that the computer has Windows XP.
- A program that reads a little after the end of a block of memory finds zeros there, as in Windows.
- A game that asks again and again for the mouse, by DirectInput, no longer loses what the mouse did in between.
- Errors that a C++ program throws and catches itself, inside another one, no longer end it.
- Videos in Windows Media Video 9 are shown, in games that read them by Video for Windows.
- `avifil32.dll` gives the pictures of a video already decompressed, in Cinepak, in Windows Media
  Video 9 and in the codecs of 256 colors.
- `--check` no longer fails with the programs that use `msvcrt.dll`.
- The volume that a game chooses for all its sounds, such as *Overall* in Starships Unlimited, works.

## 0.2.1 - 2026-12-23

- BHunter opens again: 0.2.0 stopped it at its start.
- Games that start a thread suspended, or end one while it is suspended, no longer stop or stay open.
- Games read back the environment variables that they set.
- More functions of Windows that other games ask for.
- A game that asks to open a site or a document is told that it cannot, and the report says which one.
- Games that look for a network get the same errors as in Windows.
- `--help` tells the current keys of the shortcuts.

## 0.2.0 - 2026-12-22

- The volume is changed with `PageUp` and `PageDown` and muted with `Delete`, instead of `Ctrl+Alt+Up`, `Ctrl+Alt+Down`
  and `Ctrl+Alt+M`: the game sees Ctrl before the key that makes it a shortcut, and many games use Ctrl.
- The keys of the shortcuts can be changed in their own menu, Shortcuts, even to a key alone: it lists them, and the
  next keys pressed after one is clicked become its own. They are saved for all the games in
  `~/.config/wintux/shortcuts.conf`.
- The window shows the volume over the game for a moment when it changes, also in the full screen, instead of in its
  title.
- The Game menu lists the games played last, up to 8, by their folders, and opens them with their saved disc. The list
  is in `~/.local/state/wintux/recent`.
- `Open...` starts in the folder with the games, the one above the folder of the last game, and choosing a disc starts
  in the folder of the disc of the game, so that they are not looked for each time.
- The Screen menu and `F12` save a picture of the game, with its cursor, in `wintux` in the folder of pictures
  of the desktop (`~/Pictures/wintux`).
- When a game stops because of an error, the box that tells of it can open the folder of its report or copy its path,
  with `wl-copy`, `xclip` or `xsel`.
- The Screen menu can hide the pointer of the mouse over the game (`hide-pointer` in `games.conf`).
- What was chosen in the window, the full screen, the volume and the pointer, is saved when the game ends, without
  `Save options`.
- Closing the window asks the game to close, as Windows does, so that it can save what it keeps: Age of Empires wrote
  its players only then. Closing it again ends the game at once, for games that do not close.
- The registry of each game is kept between its sessions, beside its program in `wintux.reg`, in the format of the
  `.reg` files of Windows. Age of Empires no longer forgets its players and its options.
- The music tracks of a disc given by its `.cue` are played, through the commands of `mciSendCommandA` that games use:
  open the drive, times in tracks, play from one place to another, tell the window at the end, pause, stop, close.
  BHunter plays its music, and no longer says that its CD has a problem.
- In a window, a game that puts the mouse back in the same place again and again, to read how far it goes, no longer
  holds the pointer: it reaches the menu, and the game still sees how far it went. In the full screen, nothing changes.
- Age of Empires starts a match of a campaign. New pieces: files seen in memory, the size and kind of memory
  (`VirtualQuery`), text, lines, fonts and palettes of GDI drawn on the surfaces of DirectDraw, text in rectangles
  (`DrawText`), the display modes and the abilities of DirectDraw and DirectSound, comparing texts, temporary files in
  `C:\WINDOWS\TEMP`, the files and memory of Windows 3.1 (`OpenFile`, `_lread`, `GlobalAlloc`), `.wav` files read with
  `mmio`, the keyboard at any moment, and more of the system. Its minimap is drawn: a block of `GlobalAlloc` made
  moveable can grow in another place later.
- Music of MIDI files is played, through the sequencer of `mciSendCommandA`, by a synthesizer of WinTux with the
  instruments of a SoundFont bank of the system (FluidR3 GM) or of the user. Age of Empires plays its music.
- TrueType fonts, such as Arial, are drawn with Liberation Sans, which has the same sizes, read and drawn by WinTux
  itself, without shades, as Windows 98 draws text in games. Fonts with letters of one width keep Spleen.
- Boxes to write in (the class `edit`) take the keyboard when they have the focus, and draw their text and caret over
  the game, as in Windows: the name of a player can be written.
- A disc that is a folder takes the name that its game expects, for the games that WinTux knows by the name of the
  product in their program. Age of Empires plays alone only with its disc named `AOE`.
- Fonts asked with a negative height are as tall as in Windows, so that their letters are no longer cut.
- When a game does not find a file by its long name, and its folder has a short name of the disc in its place, such as
  `SUMERI_1.AI` for `Sumeria Catapults.ai`, WinTux tells that the folder was copied from the disc without the installer,
  which gives the files their long names. Age of Empires copied so stops for good while it starts a game.
- First pieces asked by the installer of Age of Empires (`AOESETUP.EXE`): the language of the user from the one of
  Linux (`GetUserDefaultLCID`, `GetSystemDefaultLangID`, the short name of a language with `GetLocaleInfoA`), copying
  and comparing texts (`lstrcpynA`, `lstrcmpA`, `lstrcmpiA`, `CharNextA`, `CharPrevA`), the memory "local" to a program
  (`LocalAlloc` and the others), the handle of the current thread and the number of joysticks. The installer still stops
  when it starts to draw its window.
- Checking whether memory can be read, written or run (`IsBadReadPtr`, `IsBadWritePtr`, `IsBadCodePtr`), asked by the
  expansion of Age of Empires, *The Rise of Rome*.
- For Take No Prisoners:
  - sheets `.cue` that write the numbers of the indexes with one digit (`INDEX 1`);
  - the flag of alignment checks, which a game may leave on: Windows never checks the alignment, and Linux stopped
    WinTux Layer at the first word out of place;
  - `GetFileInformationByHandle`, and the clock of high precision (`QueryPerformanceCounter`,
    `QueryPerformanceFrequency`), with the frequency of Windows 9x;
  - the keyboard of DirectInput read as a list of the keys that went down and up (`SetProperty`, `GetDeviceData`);
  - the music of the disc: the format of times with a wait, and whether the drive is ready and how many tracks the
    disc has (`MCI_STATUS`); `auxSetVolume` says that there is no such device;
  - `DirectPlayEnumerateA`, which lists no way to play over a network;
  - AVI videos (`avifil32.dll`), decompressed by `msvfw32.dll`: uncompressed, run-length (RLE8) and Microsoft
    Video 1 frames of 8 bits;
  - the volume of the primary buffer of DirectSound, which changes all its sounds together;
  - the music of the disc: whether it plays, where it is and the length of each track (`MCI_STATUS`), and going to a
    place without playing (`MCI_SEEK`);
  - MIDI streams (`midiStream*`, `midiOut*`): a song sent in parts and played with the instruments of the
    sequencer, with the game told of each part when it was played.
- For Revenant, in its version of GOG:
  - DirectDraw 4 and the first pieces of Direct3D 3 that a game that draws its 3D by itself asks for: devices,
    viewports, materials, lights, the states of light, render and texture stages, matrices, scenes and textures of
    16 bits with 4 bits of alpha (ARGB4444), loaded from a surface. Direct3D still draws nothing;
  - threads: `DuplicateHandle`, `PulseEvent`, `CreateThread` with flags other than suspended, and `SuspendThread` and
    `ResumeThread`, which stop a thread in the code of the game, or when it leaves Windows if it waits there. The sound
    of Miles stops the main thread of the game each time it plays;
  - `DirectSoundEnumerateA`, without which Miles plays nothing, and `SetPriorityClass`;
  - `waveOut`: blocks of sound played one after the other, with an event told of each one that ends;
  - `msvcr120.dll`, the C library of Visual C++ 2013, which Windows does not bring: what the DLLs that decode Ogg
    Vorbis use. The `_inmm.dll` of GOG is no longer replaced by our `winmm`: it plays the music of the disc from its
    files;
  - the `.ini` files of games (`GetPrivateProfileStringA`, `GetPrivateProfileIntA`, `WritePrivateProfileStringA`,
    `GetProfileStringA`), text with space between its letters (`SetTextCharacterExtra`), and more of the system;
  - its videos are in `Disk2`, but its file still points to `Resources\FMV`: WinTux gives the folder where they are,
    only when the other one is missing;
  - what its screen to save writes with GDI: the origin of the drawings of a context (`SetViewportOrgEx`), texts
    aligned from the current position (`SetTextAlign`), and how many letters fit in a space
    (`GetTextExtentExPointA`).
- For Railroad Tycoon II:
  - the music of the disc with commands written as text (`mciSendStringA`): open, set, play, stop, close and
    status, with the answer written as text;
  - the menus of the program (`LoadMenuA`, `CheckMenuItem`, `EnableMenuItem`, `SetMenu`, `DrawMenuBar`): they are
    kept, with which entries are checked or grayed, but not shown. Accelerators are also found by name;
  - the cursors that a game makes from a bitmap (`CreateBitmapIndirect`, `CreateIconIndirect`): WinTux draws them
    over the picture, and in captures. A window whose class has no cursor keeps the one that the game chose;
  - `ToAscii`, `AdjustWindowRect(Ex)`, `OffsetRect`, `ScreenToClient`, `IsWindow`, `IsWindowVisible`, `GetParent`,
    `IsChild`, `MessageBeep`, `GdiSetBatchLimit`, `SetEndOfFile` and `FlushFileBuffers`;
  - a mixer that does not exist (`mixerOpen` and the others answer that there is no such device).

## 0.1.0 - 2026-12-21

- Workspace with the executable and the logic crate, pinned Rust version, lints and `make check`.
- `wintux --version` and `wintux --help`.
- `wintux --check GAME.EXE`: lists the functions that a 32-bit program, and the DLLs in its folder, take from Windows.
- `wintux GAME.EXE`: loads and runs a 32-bit program and the DLLs in its folder, which are moved when their address is
  in use. A function that is not implemented yet ends the program, by name, only if it is called.
- The game is in a window, whose size can be changed. `--full-screen` changes that, `--window` is the opposite, and
  `--save` keeps either of them for the game.
- `wintux` alone opens a window where a game is chosen.
- Only 32-bit Windows programs are opened. For MS-DOS, 16-bit, 64-bit, .NET and other files, a warning says what the
  file is.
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
