//! Makes small images of CD-ROMs, only for the tests. The ones of `wintux` include this file too.

const SECTOR: usize = 2048;

/// Makes an image with these files, in folders separated by `/`. With `is_joliet`, the names are the ones of Joliet, and
/// the plain ones are an empty disc.
pub fn write(name: &str, files: &[(&str, &[u8])], is_joliet: bool) -> Vec<u8> {
    let mut image = vec![0; SECTOR * 16];
    let descriptors = if is_joliet { 3 } else { 2 };
    image.resize(SECTOR * (16 + descriptors), 0);
    let root = add_folder(&mut image, files, is_joliet);
    if is_joliet {
        let empty = add_folder(&mut image, &[], false);
        describe(&mut image[SECTOR * 16..], "PLAIN", empty, false);
        describe(&mut image[SECTOR * 17..], name, root, true);
    } else {
        describe(&mut image[SECTOR * 16..], name, root, false);
    }
    let end = &mut image[SECTOR * (16 + descriptors - 1)..];
    end[0] = 255;
    end[1..6].copy_from_slice(b"CD001");
    image
}

fn describe(sector: &mut [u8], name: &str, root: (usize, usize), is_joliet: bool) {
    sector[0] = if is_joliet { 2 } else { 1 };
    sector[1..6].copy_from_slice(b"CD001");
    let mut name = encode(name, is_joliet);
    let space = encode(" ", is_joliet);
    while name.len() < 32 {
        name.extend(&space);
    }
    sector[40..72].copy_from_slice(&name[..32]);
    if is_joliet {
        sector[88..91].copy_from_slice(b"%/E");
    }
    let record = record(&[0], root, true);
    sector[156..156 + record.len()].copy_from_slice(&record);
}

fn encode(name: &str, is_joliet: bool) -> Vec<u8> {
    if is_joliet { name.encode_utf16().flat_map(u16::to_be_bytes).collect() } else { name.as_bytes().to_vec() }
}

/// Adds the content first and then the folder. Returns its sector and its size.
fn add_folder<'a>(image: &mut Vec<u8>, files: &[(&'a str, &[u8])], is_joliet: bool) -> (usize, usize) {
    let mut files = files.to_vec();
    files.sort_unstable();
    let mut records = vec![record(&[0], (0, 0), true), record(&[1], (0, 0), true)];
    let mut last_folder = "";
    for &(path, data) in &files {
        match path.split_once('/') {
            None => {
                let place = (add(image, data), data.len());
                // As most discs do: a version and, without an extension, a dot.
                let dot = if path.contains('.') { "" } else { "." };
                records.push(record(&encode(&format!("{path}{dot};1"), is_joliet), place, false));
            }
            Some((folder, _)) if folder == last_folder => {}
            Some((folder, _)) => {
                let rest = |path: &'a str| path.split_once('/').filter(|(name, _)| *name == folder);
                let inside: Vec<_> =
                    files.iter().filter_map(|&(path, data)| rest(path).map(|(_, rest)| (rest, data))).collect();
                let place = add_folder(image, &inside, is_joliet);
                records.push(record(&encode(folder, is_joliet), place, true));
                last_folder = folder;
            }
        }
    }
    let mut folder = Vec::new();
    for record in records {
        if folder.len() % SECTOR + record.len() > SECTOR {
            folder.resize(folder.len().next_multiple_of(SECTOR), 0);
        }
        folder.extend(record);
    }
    folder.resize(folder.len().next_multiple_of(SECTOR), 0);
    (add(image, &folder), folder.len())
}

/// Returns the sector where the data is.
fn add(image: &mut Vec<u8>, data: &[u8]) -> usize {
    let sector = image.len() / SECTOR;
    image.extend(data);
    image.resize(image.len().next_multiple_of(SECTOR), 0);
    sector
}

fn record(name: &[u8], (sector, size): (usize, usize), is_folder: bool) -> Vec<u8> {
    let mut record = vec![0; 33];
    for (at, number) in [(2, sector), (10, size)] {
        let number = u32::try_from(number).expect("a small image");
        record[at..at + 4].copy_from_slice(&number.to_le_bytes());
        record[at + 4..at + 8].copy_from_slice(&number.to_be_bytes());
    }
    record[18..25].copy_from_slice(&[98, 3, 31, 12, 0, 0, 0]);
    record[25] = if is_folder { 2 } else { 0 };
    record[32] = u8::try_from(name.len()).expect("a short name");
    record.extend(name);
    record.resize(record.len().next_multiple_of(2), 0);
    record[0] = u8::try_from(record.len()).expect("a short name");
    record
}
