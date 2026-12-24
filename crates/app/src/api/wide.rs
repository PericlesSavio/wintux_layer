//! The functions of texts with characters of 16 bits, whose names end with `W`, of programs made for Windows NT and
//! later. Each one gives its texts, turned into the code page 1252, to the one that ends with `A`.

use wintux_core::text;

use super::error::Error;
use crate::guest::{Address, BadAddress};
use crate::state;

/// A text that a program gave, for a function that ends with `A`.
pub struct Narrow {
    text: Option<Vec<u8>>,
    from: Address,
}

/// What is not a text stays as it is: null, the numbers in place of a name, and the addresses that cannot be read,
/// which the other function then refuses.
pub fn narrow(from: Address) -> Narrow {
    let is_number = from.0 >> 16 == 0;
    let text = if is_number { None } else { from.read_wide_text().ok() };
    let text = text.map(|text| {
        let (mut bytes, _) = text::encode_known(&text);
        bytes.push(0);
        bytes
    });
    Narrow { text, from }
}

impl Narrow {
    /// Where the text is, while this value exists.
    pub fn at(&self) -> Address {
        self.text.as_deref().map_or(self.from, address_of)
    }
}

/// Our memory is in the same process as the one of the program, so the functions can read it.
pub fn address_of(bytes: &[u8]) -> Address {
    Address(u32::try_from(bytes.as_ptr().expose_provenance()).unwrap_or(0))
}

/// `count` characters, or all until a zero when it is negative.
pub fn narrow_part(from: Address, count: i32) -> Result<Vec<u8>, BadAddress> {
    const LONGEST: usize = 0x1_0000;
    let text = match usize::try_from(count) {
        Ok(count) => {
            let mut bytes = vec![0; count.min(LONGEST) * 2];
            from.read(&mut bytes)?;
            String::from_utf16_lossy(
                &bytes.as_chunks().0.iter().map(|&unit| u16::from_le_bytes(unit)).collect::<Vec<_>>(),
            )
        }
        Err(_) => from.read_wide_text()?,
    };
    Ok(text::encode_known(&text).0)
}

pub fn widen(bytes: &[u8]) -> Vec<u8> {
    text::decode(bytes).encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// Lets a function that ends with `A` write a text of up to `size` characters, and gives it to the program. Returns
/// what the function returned.
pub fn give(to: Address, size: u32, write: impl FnOnce(Address, u32) -> u32) -> u32 {
    const LONGEST: u32 = 0x1_0000;
    let size = size.min(LONGEST);
    // One more, so that there is an address even without room.
    let mut text = vec![0u8; size as usize + 1];
    let place = Address(u32::try_from(text.as_mut_ptr().expose_provenance()).unwrap_or(0));
    let result = write(place, size);
    let mut written = vec![0; size as usize];
    let is_read = place.read(&mut written).is_ok();
    drop(text);
    if let Some(end) = written.iter().position(|&byte| byte == 0).filter(|_| is_read)
        && to.write(&widen(&written[..=end])).is_err()
    {
        state::set_last_error(Error::NOACCESS.0);
        return 0;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn texts_go_to_the_code_page_and_back() {
        let wide = units("Ação €\0");
        let text = narrow(address_of(&wide));
        assert_eq!(text.at().read_text(100).unwrap().unwrap(), b"A\xE7\xE3o \x80");
        assert_eq!(widen(b"A\xE7\xE3o \x80\0"), wide);
        assert_eq!(narrow_part(address_of(&wide), 2).unwrap(), b"A\xE7");
        assert_eq!(narrow_part(address_of(&wide), -1).unwrap(), b"A\xE7\xE3o \x80");
    }

    #[test]
    fn numbers_and_null_are_not_texts() {
        for number in [0, 32512] {
            assert_eq!(narrow(Address(number)).at(), Address(number));
        }
    }
}
