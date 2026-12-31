//! The menu above the game, when it is in a window: where everything is, and what a click there means. It becomes
//! pictures, which someone else shows.

use crate::font::{Font, LETTER_HEIGHT, LETTER_WIDTH};
use crate::input::{Action, VolumeChange};
use crate::keys::{Keys, Name};
use crate::pad::Mode;
use crate::pe;
use crate::pixels::Picture;
use crate::text;

use std::sync::OnceLock;

/// What the menu is made of. Later ones are over the ones before.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    Fill { x: u32, y: u32, width: u32, height: u32, color: u32 },
    Text { x: u32, y: u32, text: String, color: u32 },
    Picture { x: u32, y: u32, picture: Picture },
}

/// Draws the shapes that are inside of a picture. What is outside of it is not drawn.
pub(crate) fn paint(shapes: &[Shape], width: u32, height: u32) -> Picture {
    let mut colors = vec![BACKGROUND; (width * height) as usize];
    let mut dot = |x: u32, y: u32, color| {
        if x < width && y < height {
            colors[(y * width + x) as usize] = color;
        }
    };
    for shape in shapes {
        match shape {
            Shape::Fill { x, y, width, height, color } => {
                for row in *y..y + height {
                    (*x..x + width).for_each(|column| dot(column, row, *color));
                }
            }
            Shape::Picture { x, y, picture } => {
                for (row, colors) in (*y..).zip(picture.colors.chunks_exact(picture.width as usize)) {
                    (*x..).zip(colors).for_each(|(column, color)| dot(column, row, *color));
                }
            }
            Shape::Text { x, y, text, color } => {
                let (text, _) = text::encode_known(text);
                for (letter, left) in text.iter().zip((*x..).step_by(LETTER_WIDTH as usize)) {
                    for (column, row) in Font::default().dots(*letter) {
                        dot(left + column, y + row, *color);
                    }
                }
            }
        }
    }
    Picture { width, height, colors }
}

/// A part of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Place {
    pub(crate) fn has(self, x: u32, y: u32) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }
}

/// What a click of the mouse did.
#[derive(Debug, PartialEq, Eq)]
pub enum Click {
    /// It was not for the menu.
    Outside,
    /// It opened or closed something, or did nothing.
    Inside,
    Do(Action),
}

#[derive(Clone)]
pub struct Texts {
    game: &'static str,
    open: &'static str,
    pub(crate) cd: &'static str,
    pub no_cd: &'static str,
    disc: &'static str,
    disc_folder: &'static str,
    restart: &'static str,
    close_game: &'static str,
    /// While the game was asked to close, and may be saving or asking something.
    pub closing: &'static str,
    /// The box of the settings: what opens it, its title and whose they are.
    pub(crate) settings: &'static str,
    pub(crate) settings_of: &'static str,
    pub(crate) general: &'static str,
    pub(crate) for_this_game: &'static str,
    pub(crate) for_new_games: &'static str,
    pub(crate) for_all_games: &'static str,
    pub(crate) defaults: &'static str,
    pub(crate) save_settings: &'static str,
    save: &'static str,
    delete_profile: &'static str,
    open_chosen: &'static str,
    pub rename: &'static str,
    pub new_name: &'static str,
    remove: &'static str,
    properties: &'static str,
    pub name_is: &'static str,
    pub program_is: &'static str,
    pub folder_is: &'static str,
    pub folder_size: &'static str,
    pub time_played: &'static str,
    pub changed_on: &'static str,
    /// How a date is written, as Windows says it.
    pub date_model: &'static str,
    pub screen_is: &'static str,
    pub pointer_is: &'static str,
    pub performance_is: &'static str,
    pub controller_is: &'static str,
    pub about: &'static str,
    quit: &'static str,
    /// What this program is, its author and its license.
    pub about_text: &'static str,
    sound: &'static str,
    pub volume: &'static str,
    volume_of_new: &'static str,
    louder: &'static str,
    quieter: &'static str,
    mute: &'static str,
    screen: &'static str,
    help: &'static str,
    pub full_screen: &'static str,
    /// The same as the one before, for the games without settings. Also in the title.
    pub full_screen_of_new: &'static str,
    /// Also in the title, when it is turned on or off.
    pub hide_pointer: &'static str,
    /// Also in the title, when it is turned on or off.
    pub show_performance: &'static str,
    /// Also in the title, when it is turned on or off.
    pub win16_inside: &'static str,
    pub(crate) controller: &'static str,
    as_joystick: &'static str,
    as_keyboard: &'static str,
    as_nothing: &'static str,
    pub(crate) click_to_change_button: &'static str,
    /// Before the number of a button of the game.
    pub(crate) game_button: &'static str,
    /// Before the number of the button that will be changed, over the game.
    pub(crate) press_button: &'static str,
    /// The same, before the name of the button of the controller whose key will be changed.
    pub(crate) press_key: &'static str,
    /// The ways of the cross of the controller.
    pub(crate) way_up: &'static str,
    pub(crate) cross: &'static str,
    pub(crate) stick: &'static str,
    pub(crate) right_stick: &'static str,
    /// The same, shorter, before each way.
    pub(crate) right_ways: &'static str,
    pub(crate) speed: &'static str,
    pub(crate) as_mouse: &'static str,
    pub(crate) as_keys: &'static str,
    pub(crate) way_down: &'static str,
    pub(crate) way_left: &'static str,
    pub(crate) way_right: &'static str,
    /// What is said of the game that is chosen in the grid.
    pub in_window: &'static str,
    pub new_games: &'static str,
    /// Instead of the grid, before the first game.
    pub no_games: &'static str,
    pub missing: &'static str,
    /// When a game tries to reach other computers.
    pub multiplayer: &'static str,
    pub no_network: &'static str,
    /// What is asked and told when a game is installed.
    pub installer: &'static str,
    pub install: &'static str,
    pub install_in: &'static str,
    pub other_folder: &'static str,
    pub choose_install_folder: &'static str,
    pub license: &'static str,
    pub installing: &'static str,
    pub wait: &'static str,
    pub installed: &'static str,
    pub not_installed: &'static str,
    pub no_program: &'static str,
    pub nothing_installed: &'static str,
    pub cannot_write: &'static str,
    capture: &'static str,
    /// In the title, before the file where the picture was saved.
    pub captured: &'static str,
    pub not_captured: &'static str,
    /// The buttons of the box that tells of an error.
    pub open_report_folder: &'static str,
    pub copy_report_path: &'static str,
    pub close: &'static str,
    pub(crate) shortcuts: &'static str,
    pub(crate) click_to_change: &'static str,
    /// Over the game while it waits for the keys of a shortcut, before its name.
    pub(crate) press_keys: &'static str,
    pub esc_cancels: &'static str,
    pub(crate) fixes: &'static str,
    /// Also in the title, when it is turned on or off.
    pub disc_in_registry: &'static str,
    /// The button that the boxes of the game get, to choose the disc while it waits.
    pub change_disc: &'static str,
    pub saved: &'static str,
    pub deleted: &'static str,
    pub not_saved: &'static str,
    /// The title of the window where a game is chosen.
    pub choose: &'static str,
    pub not_opened: &'static str,
    /// The title of the window where a disc is chosen, without a game.
    pub choose_disc: &'static str,
    /// The same, with a game.
    pub choose_disc_again: &'static str,
    /// The title of the window where a folder is chosen as the disc, without a game and with one.
    pub choose_folder: &'static str,
    pub choose_folder_again: &'static str,
    pub only_iso: &'static str,
    /// The game asked for a file, and the user chose one that it cannot see.
    pub only_in_folder: &'static str,
    pub no_disc: &'static str,
    /// The game needs the key that came with it, and what was written is not like one.
    pub game_key: &'static str,
    pub wrong_key: &'static str,
    /// The game did not take the key.
    pub refused_key: &'static str,
    /// There is no program that shows that window.
    pub no_dialog: &'static str,
    /// What is shown when the game stops because of an error, and where its report was saved.
    pub failed: &'static str,
    pub report_in: &'static str,
    pub copied_from_disc: &'static str,
    dos: &'static str,
    win16: &'static str,
    win64: &'static str,
    other_processor: &'static str,
    dot_net: &'static str,
    dll: &'static str,
    only_32_bits: &'static str,
    this_is: &'static str,
    /// The same, of a game that was just installed.
    game_is: &'static str,
    not_supported: &'static str,
    /// The buttons of the message boxes of Windows.
    pub ok: &'static str,
    pub cancel: &'static str,
    pub abort: &'static str,
    pub retry: &'static str,
    pub ignore: &'static str,
    pub yes: &'static str,
    pub no: &'static str,
}

static ENGLISH: Texts = Texts {
    game: "Game",
    cd: "CD",
    no_cd: "No CD",
    disc: "Image (.iso, .cue)...",
    disc_folder: "Folder...",
    restart: "Restart",
    close_game: "Close the game",
    closing: "closing; if it goes on, close it again to end it now",
    open: "Open...",
    settings: "Settings...",
    settings_of: "Settings",
    general: "General",
    for_this_game: "Only for this game",
    for_new_games: "For the games without settings of their own",
    for_all_games: "For all the games",
    defaults: "Restore the defaults",
    save_settings: "Save",
    save: "Save the profile of the game",
    delete_profile: "Delete the profile of the game",
    open_chosen: "Open",
    rename: "Rename...",
    new_name: "Name of the game (empty for the one of its folder):",
    remove: "Take out of the grid",
    properties: "Properties",
    name_is: "Name",
    program_is: "Program",
    folder_is: "Folder",
    folder_size: "Size of the folder",
    time_played: "Time played",
    changed_on: "Program changed on",
    date_model: "yyyy-MM-dd HH:mm",
    screen_is: "Starts in",
    pointer_is: "Hidden pointer",
    performance_is: "FPS and resources",
    controller_is: "Controller",
    about: "About",
    quit: "Quit",
    about_text: "Runs Windows games from 3.x to the XP era on Linux.\n\nPéricles S.\nLicense: GPL-3.0-or-later. Free software, without any warranty.",
    sound: "Sound",
    volume: "Volume",
    volume_of_new: "Volume of new games",
    louder: "Louder",
    quieter: "Quieter",
    mute: "Mute",
    screen: "Screen",
    help: "Help",
    full_screen: "Full screen",
    full_screen_of_new: "New games in full screen",
    hide_pointer: "Hide the mouse pointer",
    show_performance: "Show FPS and resources",
    win16_inside: "Windows 3.x games in this window",
    controller: "Controller",
    as_joystick: "Joystick",
    as_keyboard: "Keyboard and mouse",
    as_nothing: "Off",
    click_to_change_button: "Click to change a button",
    game_button: "Button",
    press_button: "On the controller, press the button",
    press_key: "Press a key, or two together (or the mouse), for",
    way_up: "Up",
    cross: "D-pad",
    stick: "Stick",
    right_stick: "Right stick",
    right_ways: "R stick",
    speed: "Speed",
    as_mouse: "Mouse",
    as_keys: "Keys",
    way_down: "Down",
    way_left: "Left",
    way_right: "Right",
    in_window: "Window",
    new_games: "New games",
    no_games: "Open a game in Game > Open...",
    missing: "not found",
    multiplayer: "Multiplayer",
    no_network: "WinTux Layer has no network yet. This game can only be played alone.",
    installer: "Installer",
    install: "Install",
    license: "Installing accepts the license of the game.",
    install_in: "Install in",
    other_folder: "Other folder",
    choose_install_folder: "Choose where to install the game",
    installing: "Installing",
    wait: "This may take some minutes.",
    installed: "Installed",
    not_installed: "Not installed",
    no_program: "The program of the game was not found. Choose it in Game > Open...",
    nothing_installed: "The installer ended without installing. Its file may be incomplete or damaged.",
    cannot_write: "Files cannot be written in this folder. Choose another one.",
    capture: "Save a picture of the screen",
    captured: "picture saved in",
    not_captured: "the picture was not saved",
    open_report_folder: "Open the folder of the report",
    copy_report_path: "Copy the path of the report",
    close: "Close",
    shortcuts: "Shortcuts",
    click_to_change: "Click to change the keys",
    press_keys: "Press the keys for",
    esc_cancels: "Esc cancels",
    fixes: "Fixes",
    disc_in_registry: "Disc path in the registry",
    change_disc: "Change disc...",
    saved: "options saved",
    deleted: "profile deleted",
    not_saved: "the options were not saved",
    choose_disc: "Choose the CD",
    choose_disc_again: "Choose the CD (the game will start again)",
    choose_folder: "Choose the folder of the CD",
    choose_folder_again: "Choose the folder of the CD (the game will start again)",
    only_iso: "This is not a CD image that can be read. For now, only .iso, .cue and .bin files are supported.",
    only_in_folder: "The game only sees the files in its own folder. Choose a file from there.",
    no_disc: "this CD cannot be used",
    choose: "Choose a game",
    not_opened: "this file cannot be opened",
    game_key: "This game asks for the key that came with it, as its installer did. Write its 24 digits:",
    wrong_key: "This is not like a key of this game, which has 24 digits, from 0 to 9 and from A to F.",
    refused_key: "The game did not accept this key.",
    no_dialog: "install kdialog or zenity to choose a game",
    failed: "The game stopped because of an error.",
    report_in: "The report was saved in",
    copied_from_disc: "This folder was copied from the CD without the installer of the game, which gives the files \
        their long names. The game may stop when it needs one of them. Install the game from its CD.",
    dos: "an MS-DOS program",
    win16: "a 16-bit Windows program",
    win64: "a 64-bit Windows program",
    other_processor: "a program for another kind of processor",
    dot_net: "a .NET program",
    dll: "a DLL, not a program",
    only_32_bits: "Only 16-bit and 32-bit Windows programs are supported.",
    this_is: "This is",
    game_is: "The game is",
    not_supported: "It is not supported.",
    ok: "OK",
    cancel: "Cancel",
    abort: "Abort",
    retry: "Retry",
    ignore: "Ignore",
    yes: "Yes",
    no: "No",
};

impl Texts {
    /// Why a file cannot be opened, for the user to read.
    pub fn refusal(&self, error: &pe::Error) -> String {
        self.refusal_of(self.this_is, error)
    }

    /// The same, for a game that an installer left.
    #[must_use]
    pub fn refusal_of_game(&self, error: &pe::Error) -> String {
        self.refusal_of(self.game_is, error)
    }

    fn refusal_of(&self, start: &str, error: &pe::Error) -> String {
        let kind = match error {
            pe::Error::Dos | pe::Error::Linear => self.dos,
            pe::Error::Win16 => self.win16,
            pe::Error::Win64 => self.win64,
            pe::Error::OtherProcessor => self.other_processor,
            pe::Error::DotNet => self.dot_net,
            pe::Error::Dll => self.dll,
            _ => return self.only_32_bits.to_owned(),
        };
        format!("{start} {kind}. {}", self.not_supported)
    }

    /// For a language as Linux writes it, such as `pt_BR.UTF-8`.
    #[must_use]
    pub fn of(language: &str) -> &'static Self {
        static PORTUGUESE: OnceLock<Texts> = OnceLock::new();
        static SPANISH: OnceLock<Texts> = OnceLock::new();
        match language.get(..2) {
            Some("pt") => PORTUGUESE.get_or_init(|| Self::read(include_str!("../../../assets/i18n/pt.ini")).0),
            Some("es") => SPANISH.get_or_init(|| Self::read(include_str!("../../../assets/i18n/es.ini")).0),
            _ => &ENGLISH,
        }
    }

    /// The texts of a file of `assets/i18n`, and the lines that it got wrong. What it does not have is in English.
    fn read(file: &'static str) -> (Self, Vec<usize>) {
        let mut texts = ENGLISH.clone();
        let mut wrong = Vec::new();
        let lines = file.lines().enumerate().map(|(index, line)| (index + 1, line.trim()));
        for (number, line) in lines.filter(|(_, line)| !line.is_empty() && !line.starts_with('#')) {
            let Some((key, text)) = line.split_once('=') else {
                wrong.push(number);
                continue;
            };
            let Some(field) = texts.field(key.trim()) else {
                wrong.push(number);
                continue;
            };
            let text = text.trim();
            // Read once for each language, so only the few texts with new lines stay in memory twice.
            *field = if text.contains("\\n") { String::leak(text.replace("\\n", "\n")) } else { text };
        }
        (texts, wrong)
    }

    fn field(&mut self, key: &str) -> Option<&mut &'static str> {
        Some(match key {
            "game" => &mut self.game,
            "cd" => &mut self.cd,
            "no_cd" => &mut self.no_cd,
            "disc" => &mut self.disc,
            "disc_folder" => &mut self.disc_folder,
            "restart" => &mut self.restart,
            "close_game" => &mut self.close_game,
            "closing" => &mut self.closing,
            "open" => &mut self.open,
            "settings" => &mut self.settings,
            "settings_of" => &mut self.settings_of,
            "general" => &mut self.general,
            "for_this_game" => &mut self.for_this_game,
            "for_new_games" => &mut self.for_new_games,
            "for_all_games" => &mut self.for_all_games,
            "defaults" => &mut self.defaults,
            "save_settings" => &mut self.save_settings,
            "save" => &mut self.save,
            "delete_profile" => &mut self.delete_profile,
            "open_chosen" => &mut self.open_chosen,
            "rename" => &mut self.rename,
            "new_name" => &mut self.new_name,
            "remove" => &mut self.remove,
            "properties" => &mut self.properties,
            "name_is" => &mut self.name_is,
            "program_is" => &mut self.program_is,
            "folder_is" => &mut self.folder_is,
            "folder_size" => &mut self.folder_size,
            "time_played" => &mut self.time_played,
            "changed_on" => &mut self.changed_on,
            "date_model" => &mut self.date_model,
            "screen_is" => &mut self.screen_is,
            "pointer_is" => &mut self.pointer_is,
            "performance_is" => &mut self.performance_is,
            "controller_is" => &mut self.controller_is,
            "about" => &mut self.about,
            "quit" => &mut self.quit,
            "about_text" => &mut self.about_text,
            "sound" => &mut self.sound,
            "volume" => &mut self.volume,
            "volume_of_new" => &mut self.volume_of_new,
            "louder" => &mut self.louder,
            "quieter" => &mut self.quieter,
            "mute" => &mut self.mute,
            "screen" => &mut self.screen,
            "help" => &mut self.help,
            "full_screen" => &mut self.full_screen,
            "full_screen_of_new" => &mut self.full_screen_of_new,
            "hide_pointer" => &mut self.hide_pointer,
            "show_performance" => &mut self.show_performance,
            "win16_inside" => &mut self.win16_inside,
            "controller" => &mut self.controller,
            "as_joystick" => &mut self.as_joystick,
            "as_keyboard" => &mut self.as_keyboard,
            "as_nothing" => &mut self.as_nothing,
            "click_to_change_button" => &mut self.click_to_change_button,
            "game_button" => &mut self.game_button,
            "press_button" => &mut self.press_button,
            "press_key" => &mut self.press_key,
            "way_up" => &mut self.way_up,
            "cross" => &mut self.cross,
            "stick" => &mut self.stick,
            "right_stick" => &mut self.right_stick,
            "right_ways" => &mut self.right_ways,
            "speed" => &mut self.speed,
            "as_mouse" => &mut self.as_mouse,
            "as_keys" => &mut self.as_keys,
            "way_down" => &mut self.way_down,
            "way_left" => &mut self.way_left,
            "way_right" => &mut self.way_right,
            "in_window" => &mut self.in_window,
            "new_games" => &mut self.new_games,
            "no_games" => &mut self.no_games,
            "missing" => &mut self.missing,
            "multiplayer" => &mut self.multiplayer,
            "no_network" => &mut self.no_network,
            "installer" => &mut self.installer,
            "install" => &mut self.install,
            "license" => &mut self.license,
            "install_in" => &mut self.install_in,
            "other_folder" => &mut self.other_folder,
            "choose_install_folder" => &mut self.choose_install_folder,
            "installing" => &mut self.installing,
            "wait" => &mut self.wait,
            "installed" => &mut self.installed,
            "not_installed" => &mut self.not_installed,
            "no_program" => &mut self.no_program,
            "nothing_installed" => &mut self.nothing_installed,
            "cannot_write" => &mut self.cannot_write,
            "capture" => &mut self.capture,
            "captured" => &mut self.captured,
            "not_captured" => &mut self.not_captured,
            "open_report_folder" => &mut self.open_report_folder,
            "copy_report_path" => &mut self.copy_report_path,
            "close" => &mut self.close,
            "shortcuts" => &mut self.shortcuts,
            "click_to_change" => &mut self.click_to_change,
            "press_keys" => &mut self.press_keys,
            "esc_cancels" => &mut self.esc_cancels,
            "fixes" => &mut self.fixes,
            "disc_in_registry" => &mut self.disc_in_registry,
            "change_disc" => &mut self.change_disc,
            "saved" => &mut self.saved,
            "deleted" => &mut self.deleted,
            "not_saved" => &mut self.not_saved,
            "choose_disc" => &mut self.choose_disc,
            "choose_disc_again" => &mut self.choose_disc_again,
            "choose_folder" => &mut self.choose_folder,
            "choose_folder_again" => &mut self.choose_folder_again,
            "only_iso" => &mut self.only_iso,
            "only_in_folder" => &mut self.only_in_folder,
            "no_disc" => &mut self.no_disc,
            "choose" => &mut self.choose,
            "not_opened" => &mut self.not_opened,
            "game_key" => &mut self.game_key,
            "wrong_key" => &mut self.wrong_key,
            "refused_key" => &mut self.refused_key,
            "no_dialog" => &mut self.no_dialog,
            "failed" => &mut self.failed,
            "report_in" => &mut self.report_in,
            "copied_from_disc" => &mut self.copied_from_disc,
            "dos" => &mut self.dos,
            "win16" => &mut self.win16,
            "win64" => &mut self.win64,
            "other_processor" => &mut self.other_processor,
            "dot_net" => &mut self.dot_net,
            "dll" => &mut self.dll,
            "only_32_bits" => &mut self.only_32_bits,
            "this_is" => &mut self.this_is,
            "game_is" => &mut self.game_is,
            "not_supported" => &mut self.not_supported,
            "ok" => &mut self.ok,
            "cancel" => &mut self.cancel,
            "abort" => &mut self.abort,
            "retry" => &mut self.retry,
            "ignore" => &mut self.ignore,
            "yes" => &mut self.yes,
            "no" => &mut self.no,
            _ => return None,
        })
    }
}

struct Item {
    label: String,
    shortcut: String,
    /// `None` for what is only told.
    action: Option<Action>,
}

/// What the options of the menu are of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    /// The game that runs.
    Running,
    /// The game that is chosen in the grid.
    Chosen,
    /// The games that have no settings yet.
    New,
}

pub struct Menu {
    pub texts: &'static Texts,
    /// What the options are of.
    pub subject: Subject,
    /// The name of the disc in the drive, or of the one for the game that will be chosen.
    pub disc: Option<String>,
    /// Whether the game starts in the full screen. It is not told of the one that runs.
    pub starts_full: bool,
    /// The game that runs is a 16-bit one, which has no disc.
    pub is_win16: bool,
    /// Whether the 16-bit games are inside this window.
    pub win16_inside: bool,
    /// The keys of the shortcuts.
    pub keys: Keys,
    open: Option<usize>,
    /// Where the menu of the game that is chosen in the grid is open.
    context: Option<(u32, u32)>,
    hovered: Option<usize>,
}

impl Texts {
    /// How the user is told what the controller is.
    #[must_use]
    pub fn mode_name(&self, mode: Mode) -> &'static str {
        match mode {
            Mode::Joystick => self.as_joystick,
            Mode::Keyboard => self.as_keyboard,
            Mode::Off => self.as_nothing,
        }
    }

    /// What a shortcut does, as the user reads it.
    pub(crate) fn shortcut_name(&self, name: Name) -> String {
        match name {
            Name::Louder => format!("{}: {}", self.volume, self.louder),
            Name::Quieter => format!("{}: {}", self.volume, self.quieter),
            Name::Mute => format!("{}: {}", self.volume, self.mute),
            Name::FullScreen => self.full_screen.to_owned(),
            Name::Capture => self.capture.to_owned(),
        }
    }
}

impl Item {
    /// Without a shortcut.
    fn plain(label: &str, action: Option<Action>) -> Self {
        Self { label: label.to_owned(), shortcut: String::new(), action }
    }
}

/// A long name would make the menu wider than the window.
pub(crate) fn shorten(name: &str) -> String {
    const MOST: usize = 32;
    if name.chars().count() <= MOST {
        return name.to_owned();
    }
    let start: String = name.chars().take(MOST - 3).collect();
    format!("{start}...")
}

/// Around each text.
const SPACE: u32 = 8;
const LINE: u32 = 4;

pub(crate) const BACKGROUND: u32 = 0x2D_2D2D;
pub(crate) const CHOSEN: u32 = 0x50_5050;
pub(crate) const LETTERS: u32 = 0xE0_E0E0;
pub(crate) const FAINT: u32 = 0x9A_9A9A;

pub(crate) fn text_width(text: &str) -> u32 {
    u32::try_from(text.chars().count()).unwrap_or(0) * LETTER_WIDTH
}

/// The menus of the bar.
#[derive(Clone, Copy)]
enum Kind {
    Game,
    Disc,
    Sound,
    Screen,
    Help,
}

const KINDS: [Kind; 5] = [Kind::Game, Kind::Disc, Kind::Sound, Kind::Screen, Kind::Help];

impl Menu {
    #[must_use]
    pub fn new(texts: &'static Texts, subject: Subject) -> Self {
        Self {
            texts,
            subject,
            disc: None,
            starts_full: false,
            is_win16: false,
            win16_inside: true,
            keys: Keys::default(),
            open: None,
            context: None,
            hovered: None,
        }
    }

    /// The height of the bar and of each item.
    #[must_use]
    pub fn height(&self) -> u32 {
        LETTER_HEIGHT + 2 * LINE
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open.is_some() || self.context.is_some()
    }

    /// Returns whether it was open.
    pub fn close(&mut self) -> bool {
        self.hovered = None;
        // Both, whichever is open.
        self.open.take().is_some() | self.context.take().is_some()
    }

    /// Opens the menu of the game that is chosen in the grid, at a position of a window of this size.
    pub fn open_context(&mut self, (x, y): (u32, u32), (width, height): (u32, u32)) {
        self.close();
        self.context = Some((x, y));
        if let Some(place) = self.popup() {
            self.context = Some((x.min(width.saturating_sub(place.width)), y.min(height.saturating_sub(place.height))));
        }
    }

    fn kinds(&self) -> impl Iterator<Item = Kind> {
        KINDS.into_iter().filter(|kind| !(self.is_win16 && matches!(kind, Kind::Disc)))
    }

    /// The names in the bar, with where they are.
    fn names(&self) -> Vec<(&'static str, Place)> {
        let mut x = 0;
        let place = |kind: Kind| {
            let name = match kind {
                Kind::Game => self.texts.game,
                Kind::Disc => self.texts.cd,
                Kind::Sound => self.texts.sound,
                Kind::Screen => self.texts.screen,
                Kind::Help => self.texts.help,
            };
            let place = Place { x, y: 0, width: text_width(name) + 2 * SPACE, height: self.height() };
            x += place.width;
            (name, place)
        };
        self.kinds().map(place).collect()
    }

    /// The entries of the menu that is open.
    fn open_items(&self, volume: u8) -> Vec<Item> {
        match (self.context, self.open) {
            (Some(_), _) => self.context_items(),
            (None, Some(open)) => self.items(open, volume),
            (None, None) => Vec::new(),
        }
    }

    fn context_items(&self) -> Vec<Item> {
        let texts = self.texts;
        let entries = [
            (texts.open_chosen, Action::OpenChosen),
            (texts.rename, Action::RenameChosen),
            (texts.settings, Action::Settings),
            (texts.delete_profile, Action::DeleteProfile),
            (texts.remove, Action::RemoveChosen),
            (texts.properties, Action::ShowProperties),
        ];
        entries.map(|(label, action)| Item::plain(label, Some(action))).into()
    }

    fn items(&self, menu: usize, volume: u8) -> Vec<Item> {
        let texts = self.texts;
        let is_running = self.subject == Subject::Running;
        let of_new = |new, one| if self.subject == Subject::New { new } else { one };
        let item = |label: &str, shortcut: String, action| Item { label: label.to_owned(), shortcut, action };
        let plain = |label: &str, action| Item::plain(label, Some(action));
        // What needs a game is told without one, but cannot be chosen.
        let of_running = |action| is_running.then_some(action);
        let marked = |is_on: bool, label: &str| format!("{} {label}", if is_on { "[x]" } else { "[ ]" });
        let keys = |name| self.keys.of(name).to_string();
        let sound = |label: &str, name, change| item(label, keys(name), Some(Action::Volume(change)));
        let Some(kind) = self.kinds().nth(menu) else { return Vec::new() };
        match kind {
            Kind::Game => {
                let has_profile = self.subject != Subject::New;
                let mut items = vec![
                    plain(texts.open, Action::Open),
                    Item::plain(texts.restart, of_running(Action::Restart)),
                    Item::plain(texts.close_game, of_running(Action::CloseGame)),
                    plain(texts.settings, Action::Settings),
                    Item::plain(texts.save, of_running(Action::Save)),
                    Item::plain(texts.delete_profile, has_profile.then_some(Action::DeleteProfile)),
                    plain(texts.quit, Action::Quit),
                ];
                // The other games are always inside.
                if self.is_win16 || !is_running {
                    let choice = plain(&marked(self.win16_inside, texts.win16_inside), Action::Win16Inside);
                    items.insert(items.len() - 1, choice);
                }
                items
            }
            Kind::Disc => {
                let name = self.disc.as_deref().map(shorten);
                let told = name.map_or_else(|| texts.no_cd.to_owned(), |name| format!("{}: {name}", texts.cd));
                vec![
                    Item::plain(&told, None),
                    plain(texts.disc, Action::Disc),
                    plain(texts.disc_folder, Action::DiscFolder),
                ]
            }
            Kind::Sound => vec![
                Item::plain(&format!("{}: {volume}%", of_new(texts.volume_of_new, texts.volume)), None),
                sound(texts.louder, Name::Louder, VolumeChange::Louder),
                sound(texts.quieter, Name::Quieter, VolumeChange::Quieter),
                sound(texts.mute, Name::Mute, VolumeChange::Mute),
            ],
            Kind::Screen => {
                let full_screen = if is_running {
                    texts.full_screen.to_owned()
                } else {
                    marked(self.starts_full, of_new(texts.full_screen_of_new, texts.full_screen))
                };
                vec![
                    item(&full_screen, keys(Name::FullScreen), Some(Action::FullScreen)),
                    item(texts.capture, keys(Name::Capture), of_running(Action::Capture)),
                ]
            }
            Kind::Help => vec![plain(texts.about, Action::About)],
        }
    }

    /// Where the open menu is.
    #[must_use]
    pub fn popup(&self) -> Option<Place> {
        const WHOLE: u8 = 100;
        let corner = match (self.context, self.open) {
            (Some(corner), _) => corner,
            (None, open) => (self.names()[open?].1.x, self.height()),
        };
        let items = self.open_items(WHOLE);
        let widest = |text: fn(&Item) -> &str| items.iter().map(|item| text_width(text(item))).max().unwrap_or(0);
        let (label, shortcut) = (widest(|item| &item.label), widest(|item| &item.shortcut));
        let between = if shortcut == 0 { 0 } else { 3 * SPACE };
        let width = label + between + shortcut + 2 * SPACE;
        Some(Place { x: corner.0, y: corner.1, width, height: self.height() * u32::try_from(items.len()).unwrap_or(0) })
    }

    fn name_at(&self, x: u32, y: u32) -> Option<usize> {
        self.names().iter().position(|(_, place)| place.has(x, y))
    }

    fn item_at(&self, x: u32, y: u32) -> Option<usize> {
        self.popup().filter(|place| place.has(x, y)).map(|place| ((y - place.y) / self.height()) as usize)
    }

    /// The mouse is at a position of the window. Returns whether something changed.
    pub fn hover(&mut self, x: u32, y: u32) -> bool {
        let before = (self.open, self.hovered);
        // With one menu open, the mouse opens the others.
        if let (true, Some(name)) = (self.open.is_some(), self.name_at(x, y)) {
            self.open = Some(name);
        }
        self.hovered = self.item_at(x, y);
        before != (self.open, self.hovered)
    }

    /// A button of the mouse was pressed.
    pub fn press(&mut self, x: u32, y: u32) -> Click {
        if let Some(name) = self.name_at(x, y) {
            self.hovered = None;
            self.context = None;
            self.open = if self.open == Some(name) { None } else { Some(name) };
            return Click::Inside;
        }
        if let Some(item) = self.item_at(x, y) {
            let action = self.open_items(0).into_iter().nth(item).and_then(|item| item.action);
            let Some(action) = action else { return Click::Inside };
            // The volume is often changed more than once.
            if !matches!(action, Action::Volume(_)) {
                self.close();
            }
            return Click::Do(action);
        }
        // The click that closes a menu does nothing else.
        if self.close() || y < self.height() { Click::Inside } else { Click::Outside }
    }

    fn text(x: u32, top: u32, text: String, color: u32) -> Shape {
        Shape::Text { x, y: top + LINE, text, color }
    }

    /// The bar, as wide as the window.
    #[must_use]
    pub fn draw_bar(&self, width: u32) -> Picture {
        paint(&self.bar(width), width, self.height())
    }

    /// The menu that is open and where it goes.
    #[must_use]
    pub fn draw_popup(&self, volume: u8) -> Option<(Place, Picture)> {
        let place = self.popup()?;
        Some((place, paint(&self.items_of_popup(volume), place.width, place.height)))
    }

    /// A box with a line of text, to show over the game.
    #[must_use]
    pub fn draw_note(&self, text: &str) -> Picture {
        let width = text_width(text) + 2 * SPACE;
        paint(&[Self::text(SPACE, 0, text.to_owned(), LETTERS)], width, self.height())
    }

    /// A box that tells the volume, with a bar as long as it is loud. It is shown over the game for a moment.
    #[must_use]
    pub fn draw_volume(&self, percent: u8) -> Picture {
        const WIDTH: u32 = 200;
        const BAR: u32 = 6;
        let height = self.height() + BAR + LINE;
        let filled = (WIDTH - 2 * SPACE) * u32::from(percent.min(100)) / 100;
        let shapes = [
            Self::text(SPACE, 0, format!("{}: {percent}%", self.texts.volume), LETTERS),
            Shape::Fill { x: SPACE, y: self.height(), width: WIDTH - 2 * SPACE, height: BAR, color: CHOSEN },
            Shape::Fill { x: SPACE, y: self.height(), width: filled, height: BAR, color: LETTERS },
        ];
        paint(&shapes, WIDTH, height)
    }

    fn bar(&self, width: u32) -> Vec<Shape> {
        let mut shapes = vec![Shape::Fill { x: 0, y: 0, width, height: self.height(), color: BACKGROUND }];
        for (index, (name, place)) in self.names().into_iter().enumerate() {
            let color = if self.open == Some(index) { CHOSEN } else { BACKGROUND };
            shapes.push(Shape::Fill { x: place.x, y: 0, width: place.width, height: place.height, color });
            shapes.push(Self::text(place.x + SPACE, 0, name.to_owned(), LETTERS));
        }
        shapes
    }

    /// From the corner of the open menu.
    fn items_of_popup(&self, volume: u8) -> Vec<Shape> {
        let Some(place) = self.popup() else { return Vec::new() };
        let mut shapes = Vec::new();
        for (index, item) in self.open_items(volume).into_iter().enumerate() {
            let top = self.height() * u32::try_from(index).unwrap_or(0);
            let is_chosen = self.hovered == Some(index) && item.action.is_some();
            let color = if is_chosen { CHOSEN } else { BACKGROUND };
            let letters = if item.action.is_some() { LETTERS } else { FAINT };
            shapes.push(Shape::Fill { x: 0, y: top, width: place.width, height: self.height(), color });
            shapes.push(Self::text(SPACE, top, item.label, letters));
            if !item.shortcut.is_empty() {
                let x = place.width - SPACE - text_width(&item.shortcut);
                shapes.push(Self::text(x, top, item.shortcut, FAINT));
            }
        }
        shapes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The letters are 8x16, so everything is 24 high.
    fn menu(language: &str) -> Menu {
        Menu::new(Texts::of(language), Subject::Running)
    }

    #[test]
    fn click_opens_chooses_and_closes() {
        let mut menu = menu("en_US.UTF-8");
        assert_eq!(menu.press(300, 100), Click::Outside);
        // `Game` has 4 letters and 8 on each side.
        assert_eq!((menu.press(47, 23), menu.open), (Click::Inside, Some(0)));
        // The longest is `Delete the profile of the game`.
        assert_eq!(menu.popup(), Some(Place { x: 0, y: 24, width: 30 * 8 + 16, height: 168 }));
        assert_eq!((menu.press(5, 30), menu.is_open()), (Click::Do(Action::Open), false));
        menu.press(5, 5);
        assert_eq!((menu.press(5, 5), menu.is_open()), (Click::Inside, false));
        menu.press(5, 5);
        assert_eq!((menu.press(300, 100), menu.is_open()), (Click::Inside, false));
        assert_eq!(menu.press(300, 5), Click::Inside);
    }

    #[test]
    fn without_a_game_what_needs_one_is_only_told() {
        let mut menu = menu("en");
        let places = menu.names();
        let actions = |menu: &Menu| -> Vec<Option<Action>> {
            (0..KINDS.len()).flat_map(|kind| menu.items(kind, 0)).map(|item| item.action).collect()
        };
        let with_game = actions(&menu);
        let not_in = |others: &[Option<Action>]| -> Vec<Action> {
            with_game.iter().filter(|action| !others.contains(action)).flatten().copied().collect()
        };
        menu.subject = Subject::Chosen;
        assert_eq!(not_in(&actions(&menu)), [Action::Restart, Action::CloseGame, Action::Save, Action::Capture]);
        menu.subject = Subject::New;
        let missing = [Action::Restart, Action::CloseGame, Action::Save, Action::DeleteProfile, Action::Capture];
        assert_eq!(not_in(&actions(&menu)), missing);
        // Everything is at the same place, and there is one choice more, for the 16-bit games.
        assert_eq!((menu.names(), actions(&menu).len()), (places, with_game.len() + 1));
        assert!(!with_game.contains(&Some(Action::Win16Inside)) && actions(&menu).contains(&Some(Action::Win16Inside)));
        menu.press(5, 5);
        assert_eq!((menu.press(5, 49), menu.is_open()), (Click::Inside, true));
    }

    #[test]
    fn options_say_which_games_they_are_of() {
        let mut menu = menu("en");
        let labels = |menu: &Menu| [(2, 0), (3, 0)].map(|(kind, item)| menu.items(kind, 5)[item].label.clone());
        assert_eq!(labels(&menu), ["Volume: 5%", "Full screen"]);
        menu.subject = Subject::Chosen;
        menu.starts_full = true;
        assert_eq!(labels(&menu), ["Volume: 5%", "[x] Full screen"]);
        menu.subject = Subject::New;
        assert_eq!(labels(&menu), ["Volume of new games: 5%", "[x] New games in full screen"]);
    }

    #[test]
    fn game_of_the_grid_has_its_own_menu() {
        let mut menu = menu("en");
        menu.open_context((630, 470), (640, 480));
        let place = menu.popup().unwrap();
        assert_eq!((place.x + place.width, place.y + place.height), (640, 480));
        assert!(menu.hover(place.x, place.y + 72) && menu.hovered == Some(3) && menu.is_open());
        assert_eq!(menu.press(place.x, place.y + 72), Click::Do(Action::DeleteProfile));
        assert!(!menu.is_open());
        menu.open_context((100, 100), (640, 480));
        assert_eq!((menu.press(5, 5), menu.open), (Click::Inside, Some(0)));
        menu.open_context((100, 100), (640, 480));
        assert_eq!((menu.press(5, 400), menu.is_open()), (Click::Inside, false));
    }

    #[test]
    fn game_of_16_bits_has_no_disc_and_chooses_where_its_windows_are() {
        let mut menu = menu("en");
        menu.is_win16 = true;
        let names: Vec<_> = menu.names().into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["Game", "Sound", "Screen", "Help"]);
        let labels = |menu: &Menu| menu.items(0, 0).into_iter().map(|item| item.label).collect::<Vec<_>>();
        assert_eq!(labels(&menu)[6], "[x] Windows 3.x games in this window");
        menu.win16_inside = false;
        assert_eq!(labels(&menu)[6], "[ ] Windows 3.x games in this window");
        menu.press(5, 5);
        assert_eq!(menu.press(5, 24 * 7 + 1), Click::Do(Action::Win16Inside));
    }

    #[test]
    fn volume_keeps_its_menu_open() {
        let mut menu = menu("en");
        menu.press(80, 0);
        // The first line only tells the volume.
        assert_eq!(menu.press(90, 24), Click::Inside);
        assert_eq!(menu.press(90, 48), Click::Do(Action::Volume(VolumeChange::Louder)));
        assert_eq!(menu.press(90, 119), Click::Do(Action::Volume(VolumeChange::Mute)));
        assert!(menu.is_open());
        let shapes = menu.items_of_popup(55);
        assert!(shapes.iter().any(|shape| matches!(shape, Shape::Text { text, .. } if text == "Volume: 55%")));
    }

    #[test]
    fn mouse_changes_the_menu_only_when_one_is_open() {
        let mut menu = menu("en");
        assert!(!menu.hover(50, 5));
        menu.press(5, 5);
        assert!(menu.hover(50, 5) && menu.open == Some(1));
        assert!(menu.hover(60, 50) && menu.hovered == Some(1) && !menu.hover(61, 51));
        assert!(menu.hover(600, 300) && menu.hovered.is_none() && menu.is_open());
        assert!(menu.close() && !menu.close());
    }

    #[test]
    fn refusal_says_what_the_file_is() {
        let only = "Só há suporte a programas de Windows de 16 e de 32 bits.";
        let refusal = |error| Texts::of("pt_BR.UTF-8").refusal(&error);
        assert_eq!(refusal(pe::Error::Win16), "Este arquivo é um programa de Windows de 16 bits. Não é suportado.");
        let game = Texts::of("pt_BR.UTF-8").refusal_of_game(&pe::Error::Dos);
        assert_eq!(game, "O jogo é um programa de MS-DOS. Não é suportado.");
        assert_eq!(refusal(pe::Error::NotExecutable), only);
    }

    #[test]
    fn game_has_all_its_choices() {
        let mut menu = menu("pt");
        for (y, action) in [
            (24, Action::Open),
            (48, Action::Restart),
            (72, Action::CloseGame),
            (96, Action::Settings),
            (120, Action::Save),
            (144, Action::DeleteProfile),
        ] {
            menu.press(5, 5);
            assert_eq!(menu.press(5, y), Click::Do(action));
        }
        for (y, action) in [(48, Action::Disc), (72, Action::DiscFolder)] {
            menu.press(60, 5);
            assert_eq!(menu.press(60, y), Click::Do(action));
        }
        // After `Jogo`, `CD`, `Som` and `Tela`.
        menu.press(180, 5);
        assert_eq!(menu.press(180, 24), Click::Do(Action::About));
    }

    #[test]
    fn disc_menu_tells_which_one() {
        let mut menu = menu("pt");
        let told = |menu: &mut Menu| {
            menu.close();
            menu.press(60, 5);
            let shapes = menu.items_of_popup(100);
            shapes.into_iter().find_map(|shape| match shape {
                Shape::Text { text, y, .. } if y < 24 => Some(text),
                _ => None,
            })
        };
        assert_eq!(told(&mut menu).as_deref(), Some("Sem CD"));
        menu.disc = Some("starcraft.iso".to_owned());
        assert_eq!(told(&mut menu).as_deref(), Some("CD: starcraft.iso"));
        menu.disc = Some("a".repeat(40));
        assert_eq!(told(&mut menu), Some(format!("CD: {}...", "a".repeat(29))));
        // Only told: a click there does nothing.
        assert_eq!(menu.press(60, 30), Click::Inside);
    }

    #[test]
    fn each_language_has_every_text_once() {
        const KEYS: &[&str] = &[
            "game",
            "cd",
            "no_cd",
            "disc",
            "disc_folder",
            "restart",
            "close_game",
            "closing",
            "open",
            "settings",
            "settings_of",
            "general",
            "for_this_game",
            "for_new_games",
            "for_all_games",
            "defaults",
            "save_settings",
            "save",
            "delete_profile",
            "open_chosen",
            "rename",
            "new_name",
            "remove",
            "properties",
            "name_is",
            "program_is",
            "folder_is",
            "folder_size",
            "time_played",
            "changed_on",
            "date_model",
            "screen_is",
            "pointer_is",
            "performance_is",
            "controller_is",
            "about",
            "quit",
            "about_text",
            "sound",
            "volume",
            "volume_of_new",
            "louder",
            "quieter",
            "mute",
            "screen",
            "help",
            "full_screen",
            "full_screen_of_new",
            "hide_pointer",
            "show_performance",
            "win16_inside",
            "controller",
            "as_joystick",
            "as_keyboard",
            "as_nothing",
            "click_to_change_button",
            "game_button",
            "press_button",
            "press_key",
            "way_up",
            "cross",
            "stick",
            "right_stick",
            "right_ways",
            "speed",
            "as_mouse",
            "as_keys",
            "way_down",
            "way_left",
            "way_right",
            "in_window",
            "new_games",
            "no_games",
            "missing",
            "multiplayer",
            "no_network",
            "installer",
            "install",
            "license",
            "install_in",
            "other_folder",
            "choose_install_folder",
            "installing",
            "wait",
            "installed",
            "not_installed",
            "no_program",
            "nothing_installed",
            "cannot_write",
            "capture",
            "captured",
            "not_captured",
            "open_report_folder",
            "copy_report_path",
            "close",
            "shortcuts",
            "click_to_change",
            "press_keys",
            "esc_cancels",
            "fixes",
            "disc_in_registry",
            "change_disc",
            "saved",
            "deleted",
            "not_saved",
            "choose_disc",
            "choose_disc_again",
            "choose_folder",
            "choose_folder_again",
            "only_iso",
            "only_in_folder",
            "no_disc",
            "choose",
            "not_opened",
            "game_key",
            "wrong_key",
            "refused_key",
            "no_dialog",
            "failed",
            "report_in",
            "copied_from_disc",
            "dos",
            "win16",
            "win64",
            "other_processor",
            "dot_net",
            "dll",
            "only_32_bits",
            "this_is",
            "game_is",
            "not_supported",
            "ok",
            "cancel",
            "abort",
            "retry",
            "ignore",
            "yes",
            "no",
        ];
        for file in [include_str!("../../../assets/i18n/pt.ini"), include_str!("../../../assets/i18n/es.ini")] {
            let (texts, wrong) = Texts::read(file);
            assert!(wrong.is_empty(), "{wrong:?}");
            let lines = file.lines().filter(|line| !line.starts_with('#'));
            let keys: Vec<&str> = lines.filter_map(|line| Some(line.split_once(" = ")?.0)).collect();
            assert_eq!(keys, KEYS);
            let mut english = ENGLISH.clone();
            for key in KEYS {
                // Translated, except for what is the same in every language.
                let same = *english.field(key).unwrap() == *texts.clone().field(key).unwrap();
                assert!(
                    !same
                        || [
                            "cd",
                            "volume",
                            "open",
                            "restart",
                            "ok",
                            "abort",
                            "no",
                            "as_joystick",
                            "general",
                            "stick",
                            "as_mouse"
                        ]
                        .contains(key),
                    "{key}"
                );
            }
        }
        let (texts, wrong) = Texts::read("# comment\n\ngame = Spiel\nabout_text = a\\nb\nnothing\nother = x\n");
        assert_eq!((texts.game, texts.about_text, texts.quit, wrong), ("Spiel", "a\nb", "Quit", vec![5, 6]));
    }

    #[test]
    fn letters_are_drawn_with_their_accents() {
        let shape = Shape::Text { x: 1, y: 0, text: "Lã".to_owned(), color: 1 };
        let picture = paint(&[shape], 17, 16);
        let rows: Vec<String> = picture
            .colors
            .chunks(17)
            .map(|row| row.iter().map(|&color| if color == 1 { '#' } else { '.' }).collect())
            .collect();
        // The foot of the `L`, and the accent above where a letter without one starts.
        assert!(rows.iter().any(|row| row[1..9].contains("######")), "{rows:#?}");
        assert!(rows[..4].iter().any(|row| row[9..].contains('#')) && !rows[1].starts_with(".#"), "{rows:#?}");
        // What does not fit is left out.
        assert_eq!(paint(&[Shape::Fill { x: 1, y: 0, width: 9, height: 9, color: 7 }], 2, 1).colors, [BACKGROUND, 7]);
    }

    #[test]
    fn screen_has_two_choices() {
        let mut menu = menu("en");
        menu.press(150, 5);
        assert_eq!(menu.press(150, 24), Click::Do(Action::FullScreen));
        menu.press(150, 5);
        assert_eq!(menu.press(150, 48), Click::Do(Action::Capture));
        menu.press(150, 5);
        assert_eq!((menu.press(150, 72), menu.is_open()), (Click::Inside, false));
    }

    #[test]
    fn volume_is_a_bar_as_long_as_it_is_loud() {
        let menu = menu("en");
        let half = menu.draw_volume(50);
        assert_eq!((half.width, half.height), (200, 34));
        let row =
            |picture: &Picture| picture.colors[(24 * picture.width) as usize..(25 * picture.width) as usize].to_vec();
        let lit = |picture: &Picture| row(picture).iter().filter(|&&color| color == LETTERS).count();
        assert_eq!(lit(&half), 92);
        assert_eq!(lit(&menu.draw_volume(100)), 184);
        assert_eq!(lit(&menu.draw_volume(0)), 0);
    }

    #[test]
    fn pictures_are_put_over_others_and_cut() {
        let mut under = Picture { width: 4, height: 3, colors: vec![0; 12] };
        under.put(&Picture { width: 2, height: 2, colors: vec![1, 2, 3, 4] }, 3, 2);
        assert_eq!(under.colors, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    }

    #[test]
    fn everything_is_inside_in_all_languages() {
        let languages = ["en", "pt_BR.UTF-8", "es_ES", "C", ""];
        for (language, subject) in languages.iter().flat_map(|&one| [(one, Subject::Running), (one, Subject::New)]) {
            let mut menu = menu(language);
            menu.subject = subject;
            for (_, name) in menu.names() {
                menu.close();
                menu.press(name.x, 0);
                let popup = menu.popup().unwrap();
                assert!(popup.x + popup.width <= 640 && popup.y + popup.height <= 480, "{language}");
                let mut ends = vec![0; popup.height as usize];
                for shape in menu.items_of_popup(100) {
                    let Shape::Text { x, y, text, .. } = shape else { continue };
                    assert!(text::encode(&text).is_some(), "{text}");
                    assert!(x >= ends[y as usize] && x + text_width(&text) < popup.width, "{language}: {text}");
                    ends[y as usize] = x + text_width(&text) + 8;
                }
            }
        }
        assert_eq!((Texts::of("pt").game, Texts::of("es").game, Texts::of("fr").game), ("Jogo", "Juego", "Game"));
    }
}
