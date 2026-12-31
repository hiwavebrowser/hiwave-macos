//! `Uint8Array`'s base64 and hex: `fromBase64`, `fromHex`, `toBase64`, `toHex`, `setFromBase64` and `setFromHex`.
use super::{detached_error, make};
use crate::iterator::wrong_receiver;
use crate::message::{tell, unworded, Part};
use crate::string::text::{fill as new_text, MAX_LENGTH};
use crate::Out;
use sg_vm::{Args, Attrs, Class, ErrorKind, Halt, Local, Scope, Store};

const STANDARD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const FOR_URLS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
/// The values of `alphabet` and `lastChunkHandling`, the default first.
const ALPHABETS: [&str; 2] = ["base64", "base64url"];
const HANDLINGS: [&str; 3] = ["loose", "strict", "stop-before-partial"];
const STRICT: usize = 1;
const STOP: usize = 2;

const WRONG_CHARACTER: &str = "Found a character that cannot be part of a valid base64 string.";
const LONE: &str = "The base64 input terminates with a single character, excluding padding (=).";
const EXTRA_BITS: &str = "The base64 input terminates with non-zero padding bits.";
const WRONG_HEX: &str = "Input string must contain hex characters in even length";

/// What a text was read as, up to its end, an error, or a group of characters whose bytes are more than were asked for.
struct Read {
    bytes: Vec<u8>,
    /// How many units these bytes took.
    units: usize,
    error: Option<Wrong>,
}

enum Wrong {
    Text(&'static str),
    /// A lone character with more after it than its padding: which of two texts Chrome gives is not known here.
    Unknown,
}

fn room_for(bytes: usize) -> Result<Vec<u8>, Halt> {
    let mut room = Vec::new();
    room.try_reserve_exact(bytes).map_err(|_| Halt::Unsupported("out of memory"))?;
    Ok(room)
}

/// `FromBase64`. As Chrome does, it reads a group of four characters to its end, errors included, before it asks whether
/// the bytes of the group fit.
fn read_base64(text: &[u16], alphabet: &[u8; 64], handling: usize, most: u64) -> Result<Read, Halt> {
    let mut bytes = room_for((text.len() as u64 / 4 * 3 + 3).min(most) as usize)?;
    let mut units = 0;
    if most == 0 {
        return Ok(Read { bytes, units, error: None });
    }
    let mut values = [None; 128];
    for (value, &character) in (0u32..).zip(alphabet) {
        values[usize::from(character)] = Some(value);
    }
    let skip = |mut i: usize| {
        while let Some(0x20 | 0x09 | 0x0A | 0x0C | 0x0D) = text.get(i) {
            i += 1;
        }
        i
    };
    let padding = u16::from(b'=');
    let error = |text| Some(Wrong::Text(text));
    let mut i = 0;
    loop {
        i = skip(i);
        let (mut bits, mut count, mut end) = (0, 0, i);
        while count < 4 {
            let Some(&unit) = text.get(i).filter(|&&unit| unit != padding) else { break };
            let Some(value) = values.get(usize::from(unit)).copied().flatten() else {
                return Ok(Read { bytes, units, error: error(WRONG_CHARACTER) });
            };
            (bits, count, end) = (bits << 6 | value, count + 1, i + 1);
            i = skip(end);
        }
        if count == 0 && i == text.len() {
            return Ok(Read { bytes, units: i, error: None });
        }
        if count < 4 {
            let mut pads = 0;
            while pads < 3 && text.get(i) == Some(&padding) {
                (pads, i) = (pads + 1, skip(i + 1));
            }
            let more = i < text.len() || pads > 2;
            let error = match (count, pads) {
                (1, 1..) if more => Some(Wrong::Unknown),
                (0, _) | (3, 2) => error(WRONG_CHARACTER),
                _ if more => error(WRONG_CHARACTER),
                (1, 1..) => error(LONE),
                (2, 2) | (3, 1) => None,
                _ if handling == STOP => return Ok(Read { bytes, units, error: None }),
                (1, _) => error(LONE),
                _ if handling == STRICT => error(LONE),
                (2, 1) => error(WRONG_CHARACTER),
                _ => None,
            };
            if error.is_some() {
                return Ok(Read { bytes, units, error });
            }
        }
        // Three bytes, of which the last ones are not there if characters are missing.
        let group = (bits << (6 * (4 - count))).to_be_bytes();
        let (made, rest) = group[1..].split_at(count - 1);
        if handling == STRICT && rest.iter().any(|&byte| byte != 0) {
            return Ok(Read { bytes, units, error: error(EXTRA_BITS) });
        }
        if (bytes.len() + made.len()) as u64 > most {
            return Ok(Read { bytes, units, error: None });
        }
        bytes.extend(made);
        units = end;
        if count < 4 {
            return Ok(Read { bytes, units: i, error: None });
        }
    }
}

/// `FromHex`. An odd length is an error before anything is read.
fn read_hex(text: &[u16], most: u64) -> Result<Read, Halt> {
    let mut read = Read { bytes: room_for((text.len() as u64 / 2).min(most) as usize)?, units: 0, error: None };
    if text.len() % 2 != 0 {
        read.error = Some(Wrong::Text(WRONG_HEX));
        return Ok(read);
    }
    let digit = |unit: u16| char::from_u32(unit.into()).and_then(|c| c.to_digit(16));
    for pair in text.chunks_exact(2).take(most.min(usize::MAX as u64) as usize) {
        let (Some(high), Some(low)) = (digit(pair[0]), digit(pair[1])) else {
            read.error = Some(Wrong::Text(WRONG_HEX));
            break;
        };
        read.bytes.push((high * 16 + low) as u8);
        read.units += 2;
    }
    Ok(read)
}

// ---- arguments ----

/// The text to read. Nothing is converted.
fn input<S: Store>(cx: &Scope<'_, S>, value: Local) -> Result<(), Halt> {
    if cx.is_string(value) {
        Ok(())
    } else {
        Err(cx.type_error("input argument must be a string"))
    }
}

/// `GetOptionsObject`: `None` for `undefined`.
fn options<'s, S: Store>(cx: &Scope<'_, S>, value: Local<'s>) -> Result<Option<Local<'s>>, Halt> {
    if cx.is_undefined(value) {
        Ok(None)
    } else if cx.is_object(value) {
        Ok(Some(value))
    } else {
        Err(cx.type_error("invalid_argument"))
    }
}

/// Which of `values` the option is, the first one if it is `undefined`.
fn option<S: Store>(cx: &Scope<'_, S>, options: Option<Local>, name: &str, values: &[&str]) -> Result<usize, Halt> {
    let Some(options) = options else { return Ok(0) };
    let value = cx.get_named(options, name)?;
    if cx.is_undefined(value) {
        return Ok(0);
    }
    let is = |name: &&str| cx.store().with_string(cx.peek(value), |units| units.iter().copied().eq(name.encode_utf16()));
    let found = if cx.is_string(value) { values.iter().position(is) } else { None };
    found.ok_or_else(|| tell(cx, ErrorKind::Type, &[Part::Text("invalid option "), Part::Value(value)]))
}

fn alphabet<S: Store>(cx: &Scope<'_, S>, options: Option<Local>) -> Result<&'static [u8; 64], Halt> {
    Ok(if option(cx, options, "alphabet", &ALPHABETS)? == 0 { STANDARD } else { FOR_URLS })
}

/// `this`, which must be a `Uint8Array`.
fn receiver<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>, method: &str) -> Out<'s> {
    let this = args.this();
    let class = if cx.is_object(this) { cx.class(this) } else { Class::Ordinary };
    match class {
        Class::Uint8Array => Ok(this),
        // Chrome's error does not see the other kinds of typed arrays.
        class if class.element_size().is_some() => Err(wrong_receiver(cx, cx.undefined(), method)),
        _ => Err(wrong_receiver(cx, this, method)),
    }
}

fn length_now<S: Store>(cx: &Scope<'_, S>, array: Local, method: &str) -> Result<u64, Halt> {
    cx.view(array).map(|view| view.length).ok_or_else(|| detached_error(cx, method))
}

// ---- from a text ----

fn write<S: Store>(cx: &Scope<'_, S>, array: Local, bytes: &[u8]) -> Result<(), Halt> {
    cx.charge(bytes.len() as u32)?;
    for (i, &byte) in (0..).zip(bytes) {
        cx.put_number(array, i, byte.into());
    }
    Ok(())
}

fn fail<S: Store>(cx: &Scope<'_, S>, wrong: &Wrong) -> Halt {
    match wrong {
        Wrong::Text(text) => cx.error(ErrorKind::Syntax, text),
        Wrong::Unknown => unworded(cx, ErrorKind::Syntax, WRONG_CHARACTER),
    }
}

/// Reads the text `string`, which is charged for before.
fn reading<S: Store>(cx: &Scope<'_, S>, string: Local, read: impl FnOnce(&[u16]) -> Result<Read, Halt>) -> Result<Read, Halt> {
    let length = cx.store().with_string(cx.peek(string), <[u16]>::len);
    cx.charge(length as u32)?;
    cx.store().with_string(cx.peek(string), read)
}

fn new_from<'s, S: Store>(cx: &'s Scope<'_, S>, read: &Read) -> Out<'s> {
    if let Some(wrong) = &read.error {
        return Err(fail(cx, wrong));
    }
    let array = make(cx, Class::Uint8Array, read.bytes.len() as u64)?;
    write(cx, array, &read.bytes)?;
    Ok(array)
}

/// Gives `array` the bytes, also those before an error, and answers with how far it got.
fn set_from<'s, S: Store>(cx: &'s Scope<'_, S>, array: Local, read: &Read) -> Out<'s> {
    write(cx, array, &read.bytes)?;
    if let Some(wrong) = &read.error {
        return Err(fail(cx, wrong));
    }
    let result = cx.object()?;
    cx.define(result, cx.key("read")?, cx.number(read.units as f64), Attrs::DATA)?;
    cx.define(result, cx.key("written")?, cx.number(read.bytes.len() as f64), Attrs::DATA)?;
    Ok(result)
}

pub(super) fn from_base64<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    input(cx, args.get(0))?;
    let options = options(cx, args.get(1))?;
    let alphabet = alphabet(cx, options)?;
    let handling = option(cx, options, "lastChunkHandling", &HANDLINGS)?;
    new_from(cx, &reading(cx, args.get(0), |text| read_base64(text, alphabet, handling, u64::MAX))?)
}

pub(super) fn from_hex<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    input(cx, args.get(0))?;
    new_from(cx, &reading(cx, args.get(0), |text| read_hex(text, u64::MAX))?)
}

pub(super) fn set_from_base64<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const NAME: &str = "Uint8Array.prototype.setFromBase64";
    let this = receiver(cx, &args, NAME)?;
    input(cx, args.get(0))?;
    let options = options(cx, args.get(1))?;
    let alphabet = alphabet(cx, options)?;
    let handling = option(cx, options, "lastChunkHandling", &HANDLINGS)?;
    let most = length_now(cx, this, NAME)?;
    set_from(cx, this, &reading(cx, args.get(0), |text| read_base64(text, alphabet, handling, most))?)
}

pub(super) fn set_from_hex<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const NAME: &str = "Uint8Array.prototype.setFromHex";
    let this = receiver(cx, &args, NAME)?;
    input(cx, args.get(0))?;
    let most = length_now(cx, this, NAME)?;
    set_from(cx, this, &reading(cx, args.get(0), |text| read_hex(text, most))?)
}

// ---- to a text ----

/// Too long is a `TypeError` here, and a `RangeError` everywhere else.
fn fitting<S: Store>(cx: &Scope<'_, S>, length: u64) -> Result<usize, Halt> {
    usize::try_from(length).ok().filter(|&length| length <= MAX_LENGTH).ok_or_else(|| cx.type_error("Invalid string length"))
}

/// Byte `i`, which the array has: nothing of the program runs while it is read.
fn byte<S: Store>(cx: &Scope<'_, S>, array: Local, i: u64) -> u32 {
    cx.number_at(array, i as u32).unwrap_or(0.0) as u32
}

pub(super) fn to_base64<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const NAME: &str = "Uint8Array.prototype.toBase64";
    let this = receiver(cx, &args, NAME)?;
    let options = options(cx, args.get(0))?;
    let alphabet = alphabet(cx, options)?;
    let bare = match options {
        Some(options) => cx.to_boolean(cx.get_named(options, "omitPadding")?),
        None => false,
    };
    let length = length_now(cx, this, NAME)?;
    // Four characters for three bytes. A group with fewer has one character more than bytes, and then the padding.
    let characters = if bare { length / 3 * 4 + if length % 3 == 0 { 0 } else { length % 3 + 1 } } else { length.div_ceil(3) * 4 };
    let characters = fitting(cx, characters)?;
    cx.charge(length as u32)?;
    new_text(cx, characters, false, |text| {
        for from in (0..length).step_by(3) {
            let count = (length - from).min(3);
            let bits = (0..count).fold(0, |bits, i| bits | byte(cx, this, from + i) << (16 - 8 * i));
            for i in 0..=count {
                text.push(alphabet[(bits >> (18 - 6 * i) & 63) as usize].into());
            }
            for _ in count..if bare { count } else { 3 } {
                text.push(b'='.into());
            }
        }
        Ok(())
    })
}

pub(super) fn to_hex<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const NAME: &str = "Uint8Array.prototype.toHex";
    let this = receiver(cx, &args, NAME)?;
    let length = length_now(cx, this, NAME)?;
    let characters = fitting(cx, length * 2)?;
    cx.charge(length as u32)?;
    new_text(cx, characters, false, |text| {
        for i in 0..length {
            let byte = byte(cx, this, i);
            for digit in [byte >> 4, byte & 15] {
                text.push(b"0123456789abcdef"[digit as usize].into());
            }
        }
        Ok(())
    })
}
