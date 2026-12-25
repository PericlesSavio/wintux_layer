//! Shows a key that was hidden with CryptoAPI, as Outlive does with the one of its box.

#![no_std]
#![no_main]

mod windows;
use windows::*;

#[link(name = "advapi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn CryptAcquireContextA(to: *mut u32, name: *const i8, provider: *const i8, kind: u32, flags: u32) -> i32;
    fn CryptReleaseContext(context: u32, flags: u32) -> i32;
    fn CryptCreateHash(context: u32, algorithm: u32, key: u32, flags: u32, to: *mut u32) -> i32;
    fn CryptHashData(hash: u32, from: *const u8, size: u32, flags: u32) -> i32;
    fn CryptDestroyHash(hash: u32) -> i32;
    fn CryptDeriveKey(context: u32, algorithm: u32, hash: u32, flags: u32, to: *mut u32) -> i32;
    fn CryptGenKey(context: u32, algorithm: u32, flags: u32, to: *mut u32) -> i32;
    fn CryptGetUserKey(context: u32, pair: u32, to: *mut u32) -> i32;
    fn CryptDestroyKey(key: u32) -> i32;
    fn CryptEncrypt(key: u32, hash: u32, last: i32, flags: u32, data: *mut u8, size: *mut u32, room: u32) -> i32;
    fn CryptDecrypt(key: u32, hash: u32, last: i32, flags: u32, data: *mut u8, size: *mut u32) -> i32;
}

const MD5: u32 = 0x8003;
const RC4: u32 = 0x6801;

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    let (name, provider) = (c"Game".as_ptr(), c"Microsoft Base Cryptographic Provider v1.0".as_ptr());
    let (mut context, mut hash, mut key, mut other) = (0, 0, 0, 0);
    // SAFETY: every pointer is valid during its call, for the size given with it.
    unsafe {
        check_error("no keys yet", CryptAcquireContextA(&mut context, name, provider, 1, 0) == 0, 0x8009_0016);
        check("new keys", CryptAcquireContextA(&mut context, name, provider, 1, 8) != 0);
        check_error("they exist", CryptAcquireContextA(&mut other, name, provider, 1, 8) == 0, 0x8009_000F);
        check("again", CryptAcquireContextA(&mut other, name, provider, 1, 0) != 0 && other != context);
        check_error("no pair", CryptGetUserKey(context, 1, &mut key) == 0, 0x8009_000D);
        check("pair", CryptGenKey(context, 1, 0, &mut key) != 0 && CryptGetUserKey(other, 1, &mut key) != 0);
        check("released", CryptReleaseContext(other, 0) != 0 && CryptReleaseContext(other, 0) == 0);

        check_error("no such sum", CryptCreateHash(context, 0x8004, 0, 0, &mut hash) == 0, 0x8009_0008);
        check("sum", CryptCreateHash(context, MD5, 0, 0, &mut hash) != 0);
        check("in parts", CryptHashData(hash, b"abc".as_ptr(), 3, 0) != 0);
        check("the rest", CryptHashData(hash, b"def".as_ptr(), 3, 0) != 0);
        check("key", CryptDeriveKey(context, RC4, hash, 0, &mut key) != 0 && CryptDestroyHash(hash) != 0);

        let mut data = *b"hidden text";
        let hidden = *b"\xa9\xa8\x51\x11\xd4\x5d\x9e\x77\x93\x17\xb9";
        let mut size = 11;
        check_error("no room", CryptEncrypt(key, 0, 1, 0, data.as_mut_ptr(), &mut size, 10) == 0, 234);
        check("hide", CryptEncrypt(key, 0, 1, 0, data.as_mut_ptr(), &mut size, 11) != 0 && size == 11);
        check("hidden", data == hidden);
        // The key went back to its start with the last part. Now, in two parts.
        let (mut first, mut rest) = (4, 7);
        check("show", CryptDecrypt(key, 0, 0, 0, data.as_mut_ptr(), &mut first) != 0);
        check("show the rest", CryptDecrypt(key, 0, 1, 0, data.as_mut_ptr().add(4), &mut rest) != 0);
        check("shown", data == *b"hidden text");
        check("no longer", CryptDestroyKey(key) != 0 && CryptDestroyKey(key) == 0);
    }
    print(b"ok");
    finish(0)
}
