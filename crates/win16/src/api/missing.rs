//! Functions of Windows that are not here, with the bytes of arguments that each one takes from the stack. With them a
//! program can go on when it calls one: it gets zero for an answer. A function that is not in this table either stops
//! the program, whose stack would be lost.
//!
//! The numbers are from Mullion (https://github.com/MullionOS/mullion), copyright (c) 2026 Juha Tanskanen, under the MIT
//! license: see `help-LICENSE.txt`. The functions with a variable number of arguments are left out.

/// Ordinal, bytes of arguments and name.
type Missing = (u16, u16, &'static str);

/// Bytes of arguments of a function, by its ordinal, or by its name when the program asked for it that way.
pub fn arguments(module: &str, ordinal: u16, name: &str) -> Option<u16> {
    let (_, table) = MISSING.iter().find(|(m, _)| *m == module)?;
    table.iter().find(|(o, _, n)| if ordinal == 0 { *n == name } else { *o == ordinal }).map(|(_, bytes, _)| *bytes)
}

#[rustfmt::skip]
const MISSING: &[(&str, &[Missing])] = &[
    (
        "COMMDLG",
        &[
            (6, 10, "FILEOPENDLGPROC"), (7, 10, "FILESAVEDLGPROC"), (8, 10, "COLORDLGPROC"),
            (13, 10, "FINDTEXTDLGPROC"), (16, 10, "FORMATCHARDLGPROC"), (19, 14, "FONTFAMILYENUMPROC"),
            (22, 10, "PRINTSETUPDLGPROC"), (23, 10, "EDITINTEGERONLY"), (25, 10, "WANTARROWS"), (28, 2, "WEP"),
            (29, 10, "DWLBSUBCLASS"), (31, 10, "DWOKSUBCLASS"),
        ],
    ),
    (
        "DDEML",
        &[
            (1, 2, "WEP"), (28, 10, "CLIENTWNDPROC"), (29, 10, "SERVERWNDPROC"), (30, 10, "SUBFRAMEWNDPROC"),
            (31, 10, "DMGWNDPROC"), (32, 10, "CONVLISTWNDPROC"), (33, 10, "MONITORWNDPROC"),
            (34, 8, "DDESENDHOOKPROC"), (35, 8, "DDEPOSTHOOKPROC"), (38, 6, "INITENUM"), (39, 10, "TERMDLGPROC"),
            (40, 10, "EMPTYQTIMERPROC"),
        ],
    ),
    (
        "GDI",
        &[
            (102, 6, "OFFSETVISRGN"), (105, 4, "SELECTVISRGN"), (121, 2, "DEATH"), (129, 2, "SAVEVISRGN"),
            (130, 2, "RESTOREVISRGN"), (169, 6, "ISDCDIRTY"), (179, 2, "GETDCSTATE"), (190, 10, "SETDCHOOK"),
            (191, 6, "GETDCHOOK"), (192, 4, "SETHOOKFLAGS"), (211, 30, "DMSTRBLT"), (230, 2, "CREATEPQ"),
            (232, 2, "EXTRACTPQ"), (233, 6, "INSERTPQ"), (234, 4, "SIZEPQ"), (235, 2, "DELETEPQ"),
            (245, 6, "GETSPOOLJOB"), (362, 2, "GDIREALIZEPALETTE"), (365, 2, "REALIZEDEFAULTPALETTE"),
            (401, 2, "GDIMOVEBITMAP"), (405, 2, "FINALGDIINIT"), (411, 2, "GETCURLOGFONT"),
            (460, 2, "GDITASKTERMINATION"), (461, 4, "SETOBJECTOWNER"),
        ],
    ),
    (
        "KERNEL",
        &[
            (26, 2, "GLOBALFREEALL"), (126, 2, "MEMORYFREED"), (130, 4, "FILECDR"),
            (133, 2, "GETEXEPTR"), (165, 2, "A20PROC"), (172, 2, "ALLOCALIAS"), (180, 8, "LONGPTRADD"),
            (310, 2, "LOCALHANDLEDELTA"), (311, 4, "GETSETKERNELDOSPROC"), (318, 4, "FATALEXITHOOK"),
            (329, 6, "K329"), (338, 4, "HASGPHANDLER"), (341, 4, "TOOLHELPHOOK"), (343, 6, "REGISTERWINOLDAPHOOK"),
            (345, 2, "ISSHAREDSELECTOR"), (354, 2, "GETAPPCOMPATFLAGS"), (404, 2, "K404"),
            (513, 12, "LOADLIBRARYEX32W"), (514, 4, "FREELIBRARY32W"), (515, 8, "GETPROCADDRESS32W"),
            (516, 6, "GETVDMPOINTER32W"),
        ],
    ),
    (
        "KEYBOARD",
        &[
            (1, 4, "INQUIRE"), (2, 8, "ENABLE"), (7, 2, "SETSPEED"), (100, 2, "SCREENSWITCHENABLE"),
            (136, 2, "ENABLEKBSYSREQ"),
        ],
    ),
    (
        "LZEXPAND",
        &[
            (11, 2, "WEP"), (40, 8, "@40"), (41, 8, "@41"),
        ],
    ),
    (
        "MMSYSTEM",
        &[
            (30, 4, "OUTPUTDEBUGSTR"), (31, 22, "DRIVERCALLBACK"), (104, 6, "JOYGETTHRESHOLD"),
            (215, 6, "MIDIOUTGETID"), (306, 8, "MIDIINPREPAREHEADER"), (307, 8, "MIDIINUNPREPAREHEADER"),
            (308, 8, "MIDIINADDBUFFER"), (312, 6, "MIDIINGETID"), (313, 12, "MIDIINMESSAGE"),
            (354, 12, "AUXOUTMESSAGE"), (421, 12, "WAVEOUTMESSAGE"), (513, 6, "WAVEINGETID"),
            (514, 12, "WAVEINMESSAGE"), (714, 10, "MCISETYIELDPROC"), (715, 8, "MCIGETDEVICEIDFROMELEMENTID"),
            (716, 6, "MCIGETYIELDPROC"), (717, 2, "MCIGETCREATORTASK"), (1222, 12, "MMIOSENDMESSAGE"),
        ],
    ),
    (
        "SHELL",
        &[
            (33, 10, "ABOUTDLGPROC"), (36, 10, "EXTRACTASSOCIATEDICON"), (37, 6, "DOENVIRONMENTSUBST"),
            (38, 4, "FINDENVIRONMENTSTRING"), (39, 10, "INTERNALEXTRACTICON"), (101, 10, "FINDEXEDLGPROC"),
            (102, 4, "REGISTERSHELLHOOK"), (103, 8, "SHELLHOOKPROC"), (106, 2, "@106"), (109, 6, "@109"),
            (110, 10, "@110"), (111, 4, "@111"), (114, 6, "@114"), (116, 6, "@116"), (117, 4, "@117"),
            (118, 6, "@118"), (120, 10, "@120"), (124, 10, "@124"),
        ],
    ),
    (
        "SOUND",
        &[
            (17, 0, "DOBEEP"),
        ],
    ),
    (
        "TOOLHELP",
        &[
            (1, 2, "WEP"),
        ],
    ),
    (
        "USER",
        &[
            (11, 10, "BEAR11"), (216, 8, "USERSEEUSERDO"), (273, 8, "CONTROLPANELINFO"),
            (274, 4, "GETNEXTQUEUEWINDOW"), (280, 4, "SETSYSTEMMENU"), (321, 4, "SETEVENTHOOK"),
            (356, 6, "LOADDIBCURSORHANDLER"), (372, 8, "GETINTERNALICONHEADER"), (499, 8, "WNETERRORTEXT"),
            (501, 14, "WNETOPENJOB"), (502, 10, "WNETCLOSEJOB"), (503, 6, "WNETABORTJOB"), (504, 6, "WNETHOLDJOB"),
            (505, 6, "WNETRELEASEJOB"), (506, 6, "WNETCANCELJOB"), (507, 8, "WNETSETJOBCOPIES"),
            (508, 12, "WNETWATCHQUEUE"), (509, 4, "WNETUNWATCHQUEUE"), (510, 12, "WNETLOCKQUEUEDATA"),
            (511, 4, "WNETUNLOCKQUEUEDATA"), (514, 2, "WNETDEVICEMODE"), (515, 8, "WNETBROWSEDIALOG"),
            (519, 4, "WNETGETERROR"), (523, 6, "WNETRESTORECONNECTION"), (526, 4, "WNETDISCONNECTDIALOG"),
            (529, 12, "WNETPROPERTYDIALOG"), (530, 8, "WNETGETDIRECTORYTYPE"), (531, 8, "WNETDIRECTORYNOTIFY"),
            (532, 16, "WNETGETPROPERTYTEXT"),
        ],
    ),
    (
        "VER",
        &[
            (1, 2, "WEP"), (12, 10, "@12"), (17, 12, "@17"), (18, 8, "@18"),
        ],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_missing_is_found_by_number_and_by_name() {
        assert_eq!(arguments("KERNEL", 517, "CALLPROC32W"), None);
        assert_eq!(arguments("KERNEL", 516, "GETVDMPOINTER32W"), Some(6));
        assert_eq!(arguments("KERNEL", 0, "GETVDMPOINTER32W"), Some(6));
        assert_eq!(arguments("KERNEL", 0, "ANOTHER"), None);
        assert_eq!(arguments("OTHER", 1, ""), None);
    }

    /// A function that is written later must leave the table, which would only confuse.
    #[test]
    fn nothing_in_the_table_exists() {
        for (module, table) in MISSING {
            for (ordinal, bytes, name) in *table {
                assert!(!crate::api::exists(module, *ordinal), "{module}.{name} exists");
                assert!(bytes % 2 == 0 && *bytes <= 32, "{module}.{name}: {bytes} bytes");
            }
        }
    }
}
