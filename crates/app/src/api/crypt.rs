//! `CryptoAPI`, a part of `advapi32.dll`: the sums and keys of the provider that every Windows has, whose keys have 40
//! bits. Only MD5 and RC4. The pairs of keys by which two computers agree on one are made without anything in them:
//! there is no network, so nothing is written with them.

#![deny(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::sync::{Mutex, MutexGuard, PoisonError};

use wintux_core::crypt::{Rc4, md5};

use crate::api::com::unsupported;
use crate::api::error::success;
use crate::api::{Error, Export, export};
use crate::guest::Address;

/// The errors that only these functions have.
impl Error {
    const BAD_KEY: Self = Self(0x8009_0003);
    const BAD_ALGORITHM: Self = Self(0x8009_0008);
    const NO_KEY: Self = Self(0x8009_000D);
    const KEYS_EXIST: Self = Self(0x8009_000F);
    const BAD_KEYS: Self = Self(0x8009_0016);
    const CRYPT_FAILED: Self = Self(0x8009_0020);
}

pub fn exports() -> Vec<Export> {
    vec![
        export("CryptAcquireContextA", 20, acquire_context as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("CryptReleaseContext", 8, release_context as extern "stdcall" fn(_, _) -> _),
        export("CryptCreateHash", 20, create_hash as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("CryptHashData", 16, hash_data as extern "stdcall" fn(_, _, _, _) -> _),
        export("CryptDestroyHash", 4, destroy_hash as extern "stdcall" fn(_) -> _),
        export("CryptDeriveKey", 20, derive_key as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("CryptGenKey", 16, generate_key as extern "stdcall" fn(_, _, _, _) -> _),
        export("CryptGetUserKey", 12, get_user_key as extern "stdcall" fn(_, _, _) -> _),
        export("CryptDestroyKey", 4, destroy_key as extern "stdcall" fn(_) -> _),
        export("CryptEncrypt", 28, encrypt as extern "stdcall" fn(_, _, _, _, _, _, _) -> _),
        export("CryptDecrypt", 24, decrypt as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("CryptExportKey", 24, export_key as extern "stdcall" fn(_, _, _, _, _, _) -> _),
        export("CryptImportKey", 24, import_key as extern "stdcall" fn(_, _, _, _, _, _) -> _),
    ]
}

/// `CALG_MD5` and `CALG_RC4`.
const MD5: u32 = 0x8003;
const RC4: u32 = 0x6801;
/// `AT_KEYEXCHANGE` and `AT_SIGNATURE`: the pairs of keys of a user.
const PAIRS: std::ops::RangeInclusive<u32> = 1..=2;

enum Key {
    /// As it starts, and as it is now.
    Rc4(Box<(Rc4, Rc4)>),
    Pair,
}

/// What the program has, by the numbers given to it. They are not kept when it ends.
struct Objects {
    last: u32,
    /// The set of keys of each context.
    contexts: BTreeMap<u32, Vec<u8>>,
    /// The sets of keys by their names, with the pairs in each one.
    sets: BTreeMap<Vec<u8>, BTreeSet<u32>>,
    hashes: BTreeMap<u32, Vec<u8>>,
    keys: BTreeMap<u32, Key>,
}

impl Objects {
    fn next(&mut self) -> u32 {
        self.last += 4;
        self.last
    }

    fn add_key(&mut self, key: Key) -> u32 {
        let number = self.next();
        self.keys.insert(number, key);
        number
    }

    fn pairs(&mut self, context: u32) -> Result<&mut BTreeSet<u32>, Error> {
        let set = self.contexts.get(&context).ok_or(Error::INVALID_HANDLE)?;
        self.sets.get_mut(set).ok_or(Error::BAD_KEYS)
    }
}

fn objects() -> MutexGuard<'static, Objects> {
    static OBJECTS: Mutex<Objects> = Mutex::new(Objects {
        last: 0,
        contexts: BTreeMap::new(),
        sets: BTreeMap::new(),
        hashes: BTreeMap::new(),
        keys: BTreeMap::new(),
    });
    OBJECTS.lock().unwrap_or_else(PoisonError::into_inner)
}

extern "stdcall" fn acquire_context(to: Address, name: Address, _provider: Address, _kind: u32, flags: u32) -> i32 {
    const NEW: u32 = 0x08;
    const DELETE: u32 = 0x10;
    /// Without a set of keys.
    const NO_SET: u32 = 0xF000_0000;
    const MAX_NAME: u32 = 260;
    let name = if name == Address(0) { Ok(Some(Vec::new())) } else { name.read_text(MAX_NAME) };
    success(name.map_err(Error::from).and_then(|name| {
        let name = name.ok_or(Error::INVALID_PARAMETER)?;
        let mut objects = objects();
        if flags & DELETE != 0 {
            return objects.sets.remove(&name).map(|_| ()).ok_or(Error::BAD_KEYS);
        }
        if flags & NO_SET == 0 {
            match (objects.sets.contains_key(&name), flags & NEW != 0) {
                (true, true) => return Err(Error::KEYS_EXIST),
                (false, false) => return Err(Error::BAD_KEYS),
                _ => {}
            }
            objects.sets.entry(name.clone()).or_default();
        }
        let number = objects.next();
        objects.contexts.insert(number, name);
        Ok(to.write_u32(number)?)
    }))
}

extern "stdcall" fn release_context(context: u32, _flags: u32) -> i32 {
    success(objects().contexts.remove(&context).map(|_| ()).ok_or(Error::INVALID_HANDLE))
}

/// A sum of what the program gives. Only MD5.
extern "stdcall" fn create_hash(context: u32, algorithm: u32, _key: u32, _flags: u32, to: Address) -> i32 {
    success((|| {
        let mut objects = objects();
        if !objects.contexts.contains_key(&context) {
            return Err(Error::INVALID_HANDLE);
        }
        check_algorithm(algorithm, MD5)?;
        let number = objects.next();
        objects.hashes.insert(number, Vec::new());
        Ok(to.write_u32(number)?)
    })())
}

fn check_algorithm(asked: u32, known: u32) -> Result<(), Error> {
    if asked == known {
        return Ok(());
    }
    unsupported(&format!("CryptoAPI algorithm {asked:#x}"));
    Err(Error::BAD_ALGORITHM)
}

/// More than any program gives at once.
const MAX_DATA: u32 = 0x100_0000;

fn read_data(from: Address, size: u32) -> Result<Vec<u8>, Error> {
    if size > MAX_DATA {
        return Err(Error::BAD_LENGTH);
    }
    let mut data = vec![0; size as usize];
    from.read(&mut data)?;
    Ok(data)
}

extern "stdcall" fn hash_data(hash: u32, from: Address, size: u32, _flags: u32) -> i32 {
    success(read_data(from, size).and_then(|data| {
        objects().hashes.get_mut(&hash).ok_or(Error::INVALID_HANDLE)?.extend(data);
        Ok(())
    }))
}

extern "stdcall" fn destroy_hash(hash: u32) -> i32 {
    success(objects().hashes.remove(&hash).map(|_| ()).ok_or(Error::INVALID_HANDLE))
}

/// The key has 40 bits, followed by zeros up to 128, as the provider makes them.
fn new_rc4(material: &[u8; 16]) -> Result<Key, Error> {
    const USED: usize = 5;
    let mut key = [0; 16];
    key[..USED].copy_from_slice(&material[..USED]);
    let key = Rc4::new(&key).ok_or(Error::CRYPT_FAILED)?;
    Ok(Key::Rc4(Box::new((key.clone(), key))))
}

/// The key that a sum gives: the same data gives the same key.
extern "stdcall" fn derive_key(context: u32, algorithm: u32, hash: u32, _flags: u32, to: Address) -> i32 {
    success((|| {
        let mut objects = objects();
        if !objects.contexts.contains_key(&context) {
            return Err(Error::INVALID_HANDLE);
        }
        check_algorithm(algorithm, RC4)?;
        let key = new_rc4(&md5(objects.hashes.get(&hash).ok_or(Error::INVALID_HANDLE)?))?;
        let number = objects.add_key(key);
        Ok(to.write_u32(number)?)
    })())
}

/// A new key, unlike any other, or a new pair of keys of the user.
extern "stdcall" fn generate_key(context: u32, algorithm: u32, _flags: u32, to: Address) -> i32 {
    success((|| {
        let mut objects = objects();
        if PAIRS.contains(&algorithm) {
            objects.pairs(context)?.insert(algorithm);
            let number = objects.add_key(Key::Pair);
            return Ok(to.write_u32(number)?);
        }
        if !objects.contexts.contains_key(&context) {
            return Err(Error::INVALID_HANDLE);
        }
        check_algorithm(algorithm, RC4)?;
        let mut material = [0; 16];
        let read = File::open("/dev/urandom").and_then(|mut source| source.read_exact(&mut material));
        read.map_err(|_| Error::CRYPT_FAILED)?;
        let number = objects.add_key(new_rc4(&material)?);
        Ok(to.write_u32(number)?)
    })())
}

extern "stdcall" fn get_user_key(context: u32, pair: u32, to: Address) -> i32 {
    success((|| {
        let mut objects = objects();
        if !objects.pairs(context)?.contains(&pair) {
            return Err(Error::NO_KEY);
        }
        let number = objects.add_key(Key::Pair);
        Ok(to.write_u32(number)?)
    })())
}

extern "stdcall" fn destroy_key(key: u32) -> i32 {
    success(objects().keys.remove(&key).map(|_| ()).ok_or(Error::INVALID_HANDLE))
}

/// Hides or shows the data where it is. With the last part, the key goes back to its start.
fn apply(key: u32, hash: u32, is_last: i32, place: Address, size: Address) -> Result<(), Error> {
    if hash != 0 {
        unsupported("CryptoAPI data summed and hidden together");
        return Err(Error::CRYPT_FAILED);
    }
    let mut data = read_data(place, size.read_u32()?)?;
    let mut objects = objects();
    let Key::Rc4(states) = objects.keys.get_mut(&key).ok_or(Error::INVALID_HANDLE)? else {
        return Err(Error::BAD_KEY);
    };
    let (start, now) = &mut **states;
    now.apply(&mut data);
    if is_last != 0 {
        now.clone_from(start);
    }
    Ok(place.write(&data)?)
}

/// What is hidden has the same size.
extern "stdcall" fn encrypt(
    key: u32,
    hash: u32,
    is_last: i32,
    _flags: u32,
    place: Address,
    size: Address,
    room: u32,
) -> i32 {
    success((|| {
        // Without data, the program only asks how much room it takes.
        if place == Address(0) {
            return Ok(());
        }
        if size.read_u32()? > room {
            return Err(Error::MORE_DATA);
        }
        apply(key, hash, is_last, place, size)
    })())
}

extern "stdcall" fn decrypt(key: u32, hash: u32, is_last: i32, _flags: u32, place: Address, size: Address) -> i32 {
    success(apply(key, hash, is_last, place, size))
}

/// Keys only go to another computer, by the network, which is not here.
extern "stdcall" fn export_key(_key: u32, _other: u32, _kind: u32, _flags: u32, _to: Address, _size: Address) -> i32 {
    unsupported("CryptoAPI key for another computer");
    success(Err(Error::CRYPT_FAILED))
}

extern "stdcall" fn import_key(
    _context: u32,
    _from: Address,
    _size: u32,
    _other: u32,
    _flags: u32,
    _to: Address,
) -> i32 {
    unsupported("CryptoAPI key from another computer");
    success(Err(Error::CRYPT_FAILED))
}
