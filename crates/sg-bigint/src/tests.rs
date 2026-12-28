//! Every answer in `chrome148.txt` is Chrome 148's; `chrome148.mjs` says how they are written.
use super::*;

const ANSWERS: &str = include_str!("chrome148.txt");

/// The cases of a section, each split into its fields.
fn section(name: &str) -> Vec<Vec<&'static str>> {
    let cases: Vec<Vec<&str>> = ANSWERS
        .lines()
        .skip_while(|line| line.strip_prefix("== ") != Some(name))
        .skip(1)
        .take_while(|line| !line.starts_with("== "))
        .map(|line| line.split('\t').collect())
        .collect();
    assert!(!cases.is_empty(), "no section {name}");
    cases
}

/// Goes on for ever.
fn go() -> impl FnMut(u32) -> bool {
    |_| true
}

/// The value both sides make from a seed.
fn made(seed: u64, len: usize) -> Vec<u64> {
    let mut state = seed;
    let mut limbs: Vec<u64> = (0..len)
        .map(|_| {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ z >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ z >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            match (seed % 3, z & 7, z & 15) {
                (1, 0, _) => 0,
                (1, 1, _) => 1,
                (1, 2, _) => 1 << 63,
                (1, 3, _) => u64::MAX,
                (2, _, 1..) => u64::MAX,
                _ => z,
            }
        })
        .collect();
    if let Some(last @ 0) = limbs.last_mut() {
        *last = 1;
    }
    limbs
}

/// The value a field names.
fn value(name: &str) -> BigInt {
    let (negative, name) = name.strip_prefix('-').map_or((false, name), |rest| (true, rest));
    if let Some((seed, len)) = name.strip_prefix('r').and_then(|made| made.split_once('x')) {
        return BigInt::from_vec(negative, made(seed.parse().unwrap(), len.parse().unwrap()));
    }
    let digits: Vec<u8> = name.bytes().collect();
    let limbs = digits.rchunks(16).map(|chunk| u64::from_str_radix(std::str::from_utf8(chunk).unwrap(), 16).unwrap());
    BigInt::from_vec(negative, limbs.collect())
}

fn fingerprint(text: &str) -> String {
    let hash = text.bytes().fold(0xCBF2_9CE4_8422_2325, |h: u64, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3));
    format!("#{hash:x}:{}", text.len())
}

/// The value as an answer has it. The digits are made here and not by the code under test.
fn show(x: &BigInt) -> String {
    let x = x.as_ref();
    assert!(x.limbs.last() != Some(&0) && !(x.negative && x.is_zero()), "not in the form it should be: {x:?}");
    let mut text = if x.negative { "-" } else { "" }.to_owned();
    match x.limbs.split_last() {
        None => text.push('0'),
        Some((last, rest)) => {
            text += &format!("{last:x}");
            rest.iter().rev().for_each(|limb| text += &format!("{limb:016x}"));
        }
    }
    if text.len() <= 33 {
        text
    } else {
        fingerprint(&text)
    }
}

fn answer(result: Result<BigInt, Error>) -> String {
    match result {
        Ok(x) => show(&x),
        Err(e) => format!("!{e:?}"),
    }
}

fn read_answer(result: Result<Option<BigInt>, Error>) -> String {
    result.map_or_else(|e| format!("!{e:?}"), |x| x.map_or("!no".to_owned(), |x| show(&x)))
}

fn sign(order: Option<Ordering>) -> String {
    order.map_or("?", |order| ["<", "=", ">"][(order as i8 + 1) as usize]).to_owned()
}

type Operator = fn(Ref, Ref, &mut Meter) -> Result<BigInt, Error>;
const OPERATORS: [(&str, Operator); 8] =
    [("+", add), ("-", sub), ("*", mul), ("/", div), ("%", rem), ("&", bit_and), ("|", bit_or), ("^", bit_xor)];

#[test]
fn operators() {
    let cases = section("operators");
    assert_eq!(cases.len(), 18 * 18 + 260 + 32 * 4 + 90);
    for case in cases {
        let (a, b) = (value(case[0]), value(case[1]));
        for ((name, operator), expected) in OPERATORS.iter().zip(&case[2..10]) {
            assert_eq!(answer(operator(a.as_ref(), b.as_ref(), &mut go())), *expected, "{} {name} {}", case[0], case[1]);
        }
        assert_eq!(sign(Some(a.as_ref().cmp(&b.as_ref()))), case[10], "{} <> {}", case[0], case[1]);
        assert_eq!(a == b, case[10] == "=");
        assert_eq!(a.as_ref().hash() == b.as_ref().hash(), a == b, "the hashes of {} and {}", case[0], case[1]);
    }
}

#[test]
fn exact_division() {
    for case in section("exact division") {
        let (q, b) = (value(case[0]), value(case[1]));
        let (b, one) = (b.as_ref(), BigInt::from(1u64));
        let product = mul(q.as_ref(), b, &mut go()).unwrap();
        let below = sub(product.as_ref(), one.as_ref(), &mut go()).unwrap();
        let above = add(below.as_ref(), b, &mut go()).unwrap();
        for (a, expected) in [product, below, above].iter().zip(case[2..].chunks(2)) {
            let a = a.as_ref();
            assert_eq!([answer(div(a, b, &mut go())), answer(rem(a, b, &mut go()))], *expected, "{} * {}", case[0], case[1]);
        }
    }
}

#[test]
fn unary() {
    for case in section("unary") {
        let x = value(case[0]);
        for (operator, expected) in [neg, bit_not, inc, dec].iter().zip(&case[1..]) {
            assert_eq!(answer(operator(x.as_ref(), &mut go())), *expected, "{case:?}");
        }
    }
}

#[test]
fn power() {
    for case in section("power") {
        assert_eq!(
            answer(pow(value(case[0]).as_ref(), value(case[1]).as_ref(), &mut go())),
            case[2],
            "{} ** {}",
            case[0],
            case[1]
        );
    }
}

#[test]
fn shifts() {
    for case in section("shifts") {
        let (x, by) = (value(case[0]), value(case[1]));
        let back = neg(by.as_ref(), &mut go()).unwrap();
        let (x, by, back) = (x.as_ref(), by.as_ref(), back.as_ref());
        let answers = [(shl as Operator, by), (shr, by), (shr, back), (shl, back)];
        for ((operator, by), expected) in answers.into_iter().zip(&case[2..]).filter(|(_, expected)| **expected != "-") {
            assert_eq!(answer(operator(x, by, &mut go())), *expected, "{case:?}");
        }
    }
}

#[test]
fn wrap() {
    for case in section("wrap") {
        let (x, bits) = (value(case[0]), case[1].parse().unwrap());
        assert_eq!(answer(as_uint_n(bits, x.as_ref(), &mut go())), case[2], "asUintN {case:?}");
        assert_eq!(answer(as_int_n(bits, x.as_ref(), &mut go())), case[3], "asIntN {case:?}");
    }
}

fn number(bits: &str) -> f64 {
    f64::from_bits(u64::from_str_radix(bits, 16).unwrap())
}

#[test]
fn numbers() {
    for case in section("to Number") {
        assert_eq!(format!("{:x}", to_f64(value(case[0]).as_ref()).to_bits()), case[1], "Number({})", case[0]);
    }
    let from = section("from Number");
    for case in &from {
        assert_eq!(answer(from_f64(number(case[0]))), case[1], "BigInt({:e})", number(case[0]));
    }
    for case in section("compare with Number") {
        let x = value(case[0]);
        let answers: String = from.iter().map(|d| sign(cmp_f64(x.as_ref(), number(d[0])))).collect();
        assert_eq!(answers, case[1], "{}", case[0]);
    }
}

/// The code units of a quoted string.
fn unquote(text: &str) -> Vec<u16> {
    let mut parts = text.trim_matches('"').split("\\u");
    let mut units: Vec<u16> = parts.next().unwrap_or("").encode_utf16().collect();
    for part in parts {
        units.push(u16::from_str_radix(&part[..4], 16).unwrap());
        units.extend(part[4..].encode_utf16());
    }
    units
}

#[test]
fn strings_and_literals() {
    for case in section("from string") {
        let units = unquote(case[0]);
        assert_eq!(read_answer(parse(&units, &mut go())), case[1], "{}", case[0]);
        let bytes: Vec<u8> = units.iter().filter_map(|&unit| u8::try_from(unit).ok()).collect();
        if bytes.len() == units.len() {
            assert_eq!(read_answer(parse(&bytes, &mut go())), case[1], "{} in Latin-1", case[0]);
        }
    }
    // So many digits of 1234567890 again and again.
    for case in section("from long string") {
        let digits: Vec<u8> = b"1234567890".iter().copied().cycle().take(case[0].parse().unwrap()).collect();
        assert_eq!(read_answer(parse(&digits, &mut go())), case[1], "{} digits", case[0]);
    }
    for case in section("literal") {
        assert_eq!(read_answer(parse_literal(&unquote(case[0]), &mut go())), case[1], "{}", case[0]);
    }
}

/// Also reads back what it wrote, in the four radixes that can be read.
#[test]
fn to_strings() {
    for case in section("to string") {
        let (x, radix) = if let Some(power) = case[0].strip_prefix('d') {
            // 10^power with a little more or less, read from its digits.
            let digits = format!("1{}", "0".repeat(power.parse().unwrap()));
            let x = parse(digits.as_bytes(), &mut go()).unwrap().unwrap();
            (add(x.as_ref(), value(case[1]).as_ref(), &mut go()).unwrap(), 10)
        } else {
            (value(case[0]), case[1].parse().unwrap())
        };
        let text = to_string(x.as_ref(), radix, &mut go()).unwrap();
        let shown = if text.len() <= 80 { text.clone() } else { fingerprint(&text) };
        assert_eq!(shown, case[2], "{} in radix {radix}", case[0]);
        let size = neg(x.as_ref(), &mut go()).unwrap();
        let size = if x.negative { size } else { x };
        let digits = text.trim_start_matches('-');
        if let Some(prefix) = [(2, "0b"), (8, "0o"), (10, ""), (16, "0x")].iter().find(|(of, _)| *of == radix) {
            let read = parse(format!("{}{digits}", prefix.1).as_bytes(), &mut go()).unwrap();
            assert!(read == Some(size), "{} read back from radix {radix}", case[0]);
        }
    }
}

#[test]
fn a_radix_there_is_not() {
    for case in section("bad radix") {
        for x in ["1", "-r1x3"] {
            let text = to_string(value(x).as_ref(), case[0].parse().unwrap(), &mut go());
            assert_eq!(format!("!{:?}", text.unwrap_err()), case[1], "radix {}", case[0]);
        }
    }
}

/// Stopped after any amount of work, an operation says so and nothing else; what it announces grows with the work.
#[test]
fn a_meter_stops_every_long_operation() {
    let (a, b) = (value("r1x900"), value("-r3x400"));
    let digits = "7".repeat(9000);
    let hex = format!("0x{digits}");
    let y = BigInt::from(6u64);
    let next = inc(a.as_ref(), &mut go()).unwrap();
    type Work<'a> = Box<dyn Fn(&mut Meter) -> Result<(), Error> + 'a>;
    let mut all: Vec<(&str, u64, Work)> = vec![
        ("**", 10_000, Box::new(|m| pow(a.as_ref(), y.as_ref(), m).map(drop))),
        ("to string", 1000, Box::new(|m| to_string(a.as_ref(), 10, m).map(drop))),
        ("from string", 500, Box::new(|m| parse(digits.as_bytes(), m).map(drop))),
        ("~", 28, Box::new(|m| bit_not(a.as_ref(), m).map(drop))),
        ("-x", 28, Box::new(|m| neg(a.as_ref(), m).map(drop))),
        ("++", 28, Box::new(|m| inc(a.as_ref(), m).map(drop))),
        ("--", 28, Box::new(|m| dec(a.as_ref(), m).map(drop))),
        ("/ by one longer in the lowest limb", 28, Box::new(|m| div(a.as_ref(), next.as_ref(), m).map(drop))),
        ("% by the same", 28, Box::new(|m| rem(a.as_ref(), next.as_ref(), m).map(drop))),
        (">>", 28, Box::new(|m| shr(a.as_ref(), y.as_ref(), m).map(drop))),
        ("asUintN", 10, Box::new(|m| as_uint_n(30_000, a.as_ref(), m).map(drop))),
        ("literal", 280, Box::new(|m| parse_literal(digits.as_bytes(), m).map(drop))),
        ("hexadecimal string", 280, Box::new(|m| parse(hex.as_bytes(), m).map(drop))),
        ("hexadecimal literal", 280, Box::new(|m| parse_literal(hex.as_bytes(), m).map(drop))),
        ("to string in radix 2", 1700, Box::new(|m| to_string(a.as_ref(), 2, m).map(drop))),
        ("to string in radix 8", 590, Box::new(|m| to_string(a.as_ref(), 8, m).map(drop))),
        ("to string in radix 16", 440, Box::new(|m| to_string(a.as_ref(), 16, m).map(drop))),
        ("<<", 28, Box::new(|m| shl(a.as_ref(), y.as_ref(), m).map(drop))),
        ("asIntN", 10, Box::new(|m| as_int_n(30_000, a.as_ref(), m).map(drop))),
    ];
    for (name, operator) in OPERATORS {
        let least = if "*/%".contains(name) { 1500 } else { 28 };
        let (a, b) = (&a, &b);
        all.push((name, least, Box::new(move |m| operator(a.as_ref(), b.as_ref(), m).map(drop))));
    }
    for (name, least, work) in all {
        let (mut units, mut announcements) = (0, 0_i64);
        let mut count = |more: u32| {
            units += u64::from(more);
            announcements += 1;
            true
        };
        assert_eq!(work(&mut count), Ok(()), "{name}");
        assert!(units >= least, "{name} announced {units} units");
        for allowed in (0..announcements).step_by(1 + announcements as usize / 40) {
            let mut left: i64 = allowed;
            let mut limited = |_: u32| {
                assert!(left >= 0, "{name} went on after being stopped");
                left -= 1;
                left >= 0
            };
            assert_eq!(work(&mut limited), Err(Error::Stopped), "{name} stopped after {allowed}");
        }
    }
}

#[test]
fn a_ref_takes_any_limbs_up_to_the_limit() {
    let new = |negative, limbs| Ref::new(negative, limbs).unwrap();
    assert!(new(true, &[0, 0]) == BigInt::ZERO.as_ref());
    assert_eq!(new(true, &[5, 0]).limbs(), [5]);
    assert_eq!(answer(rem(new(true, &[7, 0, 0]), new(false, &[0, 0]), &mut go())), "!DivisionByZero");
    assert_eq!(show(&BigInt::from(i64::MIN)), "-8000000000000000");
    assert_eq!(show(&BigInt::from(u64::MAX)), "ffffffffffffffff");
    let mut limbs = vec![0; MAX_LIMBS + 1];
    limbs[MAX_LIMBS - 1] = 1;
    assert_eq!(Ref::new(false, &limbs).map(|x| x.bit_length()), Ok(MAX_BITS - 63));
    limbs[MAX_LIMBS] = 1;
    assert_eq!(Ref::new(false, &limbs), Err(Error::TooBig));
}

/// The meter is asked before anything is allocated for a result, so an operation that never asks allocated nothing.
#[test]
fn two_limbs_never_ask_the_meter() {
    let short = |x: &BigInt| x.as_ref().limbs().len() <= 2;
    let mut asked = 0;
    let mut pairs = 0;
    for case in section("operators") {
        let (a, b) = (value(case[0]), value(case[1]));
        if !short(&a) || !short(&b) {
            continue;
        }
        for (name, operator) in OPERATORS {
            let result = operator(a.as_ref(), b.as_ref(), &mut |_| {
                asked += 1;
                true
            });
            assert!(asked == 0 || result.is_ok_and(|x| !short(&x)), "{} {name} {} asked", case[0], case[1]);
            asked = 0;
            pairs += 1;
        }
    }
    assert!(pairs >= 8 * (14 * 14 + 90), "{pairs} pairs");
    let long = value("-r5x900");
    for bits in 0..=128 {
        let never = &mut |_: u32| -> bool { panic!("asked for {bits} bits") };
        as_uint_n(bits, long.as_ref(), never).unwrap();
        as_int_n(bits, long.as_ref(), never).unwrap();
    }
}

/// Values of 128 MiB: the last ones Chrome makes and the first ones it does not.
#[test]
fn limits() {
    let m = &mut go();
    let int = |x: i64| BigInt::from(x);
    let ones = |len: usize| BigInt::from_vec(false, vec![u64::MAX; len]);
    let bit = |bit: usize| {
        let mut limbs = vec![0; bit / 64 + 1];
        limbs[bit / 64] = 1 << (bit % 64);
        BigInt::from_vec(false, limbs)
    };
    let g = MAX_BITS as usize;
    let (top, max, big) = (bit(g - 1), ones(MAX_LIMBS), int(g as i64));
    let (u, w) = (bit(g - 64), bit(g - 65));
    let minus = |x: &BigInt| BigInt { negative: true, store: x.store.clone() };
    let (minus_top, minus_max) = (minus(&top), minus(&max));
    let (top, max, u, w, minus_top, minus_max) =
        (top.as_ref(), max.as_ref(), u.as_ref(), w.as_ref(), minus_top.as_ref(), minus_max.as_ref());
    let digits = |prefix: &str, digit: u8, count: usize| {
        let mut text = prefix.as_bytes().to_vec();
        text.resize(prefix.len() + count, digit);
        text
    };
    // The operands are announced before they are read, also where the answer is an error.
    let one = int(1);
    for (operator, x, y) in
        [(add as Operator, top, one.as_ref()), (add, minus_top, minus_max), (div, top, max), (rem, minus_top, max)]
    {
        assert_eq!(answer(operator(x, y, &mut |_| false)), "!Stopped");
    }
    let mut done = 0;
    for case in section("limits") {
        let i = |x: i64| int(x);
        let result = match case[0] {
            "1n << (G - 1n)" => shl(i(1).as_ref(), i(g as i64 - 1).as_ref(), m),
            "1n << G" => shl(i(1).as_ref(), big.as_ref(), m),
            "-1n << (G - 1n)" => shl(i(-1).as_ref(), i(g as i64 - 1).as_ref(), m),
            "-1n << G" => shl(i(-1).as_ref(), big.as_ref(), m),
            "1n >> (1n - G)" => shr(i(1).as_ref(), i(1 - g as i64).as_ref(), m),
            "1n >> -G" => shr(i(1).as_ref(), i(-(g as i64)).as_ref(), m),
            "1n << (1n << 64n)" => shl(i(1).as_ref(), bit(64).as_ref(), m),
            "0n << (1n << 64n)" => shl(i(0).as_ref(), bit(64).as_ref(), m),
            "top << 1n" => shl(top, i(1).as_ref(), m),
            "w << 64n" => shl(w, i(64).as_ref(), m),
            "((1n << 64n) - 1n) << (G - 64n)" => shl(ones(1).as_ref(), i(g as i64 - 64).as_ref(), m),
            "((1n << 64n) - 1n) << (G - 63n)" => shl(ones(1).as_ref(), i(g as i64 - 63).as_ref(), m),
            "2n ** (G - 1n)" => pow(i(2).as_ref(), i(g as i64 - 1).as_ref(), m),
            "2n ** G" => pow(i(2).as_ref(), big.as_ref(), m),
            "(-2n) ** (G - 1n)" => pow(i(-2).as_ref(), i(g as i64 - 1).as_ref(), m),
            "3n ** G" => pow(i(3).as_ref(), big.as_ref(), m),
            "top ** 1n" => pow(top, i(1).as_ref(), m),
            "max ** 1n" => pow(max, i(1).as_ref(), m),
            "max + 0n" => add(max, i(0).as_ref(), m),
            "max + 1n" => add(max, i(1).as_ref(), m),
            "max - 1n" => sub(max, i(1).as_ref(), m),
            "top + 1n" => add(top, i(1).as_ref(), m),
            "top - -1n" => sub(top, i(-1).as_ref(), m),
            "-top - 1n" => sub(minus_top, i(1).as_ref(), m),
            "0n - top" => sub(i(0).as_ref(), top, m),
            "top - top" => sub(top, top, m),
            "u + 1n" => add(u, i(1).as_ref(), m),
            "w + 1n" => add(w, i(1).as_ref(), m),
            "max + top" => add(max, top, m),
            "++top" => inc(top, m),
            "--top" => dec(top, m),
            "++max" => inc(max, m),
            "neg --max" => dec(minus_max, m),
            "~top" => bit_not(top, m),
            "~max" => bit_not(max, m),
            "~-max" => bit_not(minus_max, m),
            "-max" => neg(max, m),
            "top * 0n" => mul(top, i(0).as_ref(), m),
            "top * 1n" => mul(top, i(1).as_ref(), m),
            "u * 1n" => mul(u, i(1).as_ref(), m),
            "w * 2n" => mul(w, i(2).as_ref(), m),
            "w * (1n << 64n)" => mul(w, bit(64).as_ref(), m),
            "w * (1n << 63n)" => mul(w, bit(63).as_ref(), m),
            "max / max" => div(max, max, m),
            "1n / max" => div(i(1).as_ref(), max, m),
            "max % max" => rem(max, max, m),
            "-top & -1n" => bit_and(minus_top, i(-1).as_ref(), m),
            "top & -1n" => bit_and(top, i(-1).as_ref(), m),
            "-top & 3n" => bit_and(minus_top, i(3).as_ref(), m),
            "0n & -top" => bit_and(i(0).as_ref(), minus_top, m),
            "-top | 1n" => bit_or(minus_top, i(1).as_ref(), m),
            "top | -2n" => bit_or(top, i(-2).as_ref(), m),
            "-top | -2n" => bit_or(minus_top, i(-2).as_ref(), m),
            "top ^ -1n" => bit_xor(top, i(-1).as_ref(), m),
            "-top ^ 2n" => bit_xor(minus_top, i(2).as_ref(), m),
            "-top ^ 0n" => bit_xor(minus_top, i(0).as_ref(), m),
            "-top ^ -1n" => bit_xor(minus_top, i(-1).as_ref(), m),
            "-max >> 1n" => shr(minus_max, i(1).as_ref(), m),
            "-max >> 64n" => shr(minus_max, i(64).as_ref(), m),
            "BigInt.asUintN(2 ** 30 - 64, -max)" => as_uint_n(MAX_BITS, minus_max, m),
            "BigInt.asUintN(2 ** 30 - 64, -5n)" => as_uint_n(MAX_BITS, i(-5).as_ref(), m),
            "BigInt.asUintN(2 ** 30 - 63, -5n)" => as_uint_n(MAX_BITS + 1, i(-5).as_ref(), m),
            "BigInt.asUintN(2 ** 30 - 65, max)" => as_uint_n(MAX_BITS - 1, max, m),
            "BigInt.asIntN(2 ** 30 - 64, max)" => as_int_n(MAX_BITS, max, m),
            "BigInt.asIntN(2 ** 30 - 64, top)" => as_int_n(MAX_BITS, top, m),
            "BigInt.asIntN(2 ** 30 - 64, -top)" => as_int_n(MAX_BITS, minus_top, m),
            "BigInt.asIntN(2 ** 30 - 63, max)" => as_int_n(MAX_BITS + 1, max, m),
            text => {
                let (shift, radix, negative) = match text {
                    "(1n << 536870887n).toString(2)" => (536_870_887, 2, false),
                    "(1n << 536870888n).toString(2)" => (536_870_888, 2, false),
                    "(-1n << 536870886n).toString(2)" => (536_870_886, 2, true),
                    "(1n << 838860762n).toString(3)" => (838_860_762, 3, false),
                    "(-1n << 838860760n).toString(3)" => (838_860_760, 3, true),
                    _ => {
                        let text = match text {
                            r#"BigInt("0x" + "f".repeat(2 ** 28 - 16))"# => digits("0x", b'f', (1 << 28) - 16),
                            r#"BigInt("0x1" + "f".repeat(2 ** 28 - 16))"# => digits("0x1", b'f', (1 << 28) - 16),
                            r#"BigInt("0o" + "7".repeat(21 * (2 ** 24 - 1)))"# => digits("0o", b'7', 21 * MAX_LIMBS),
                            r#"BigInt("0o" + "7".repeat(21 * (2 ** 24 - 1) + 1))"# => digits("0o", b'7', 21 * MAX_LIMBS + 1),
                            r#"BigInt("1".repeat(19 * (2 ** 24 - 1) + 1))"# => digits("", b'1', 19 * MAX_LIMBS + 1),
                            other => panic!("no program for {other}"),
                        };
                        // Hundreds of millions of digits take a build without optimisation minutes.
                        if case[1] != "!no" && cfg!(debug_assertions) {
                            continue;
                        }
                        assert_eq!(size(parse(&text, m).map(|x| x.ok_or("!no"))), case[1], "{}", case[0]);
                        done += 1;
                        continue;
                    }
                };
                if !case[1].starts_with('!') && cfg!(debug_assertions) {
                    continue;
                }
                let x = BigInt { negative, ..bit(shift) };
                let text = to_string(x.as_ref(), radix, m).map(|text| format!("{} characters", text.len()));
                assert_eq!(text.unwrap_or_else(|e| format!("!{e:?}")), case[1], "{}", case[0]);
                done += 1;
                continue;
            }
        };
        assert_eq!(size(result.map(Ok)), case[1], "{}", case[0]);
        done += 1;
    }
    assert!(done >= 69, "{done} cases");
}

/// Sign, length and lowest limb, for a value too long to write out.
fn size(result: Result<Result<BigInt, &str>, Error>) -> String {
    match result {
        Err(e) => format!("!{e:?}"),
        Ok(Err(no)) => no.to_owned(),
        Ok(Ok(x)) => {
            let x = x.as_ref();
            let low = x.limbs.first().copied().unwrap_or(0);
            format!("{}{}:{low:x}", if x.negative { "-" } else { "" }, x.bit_length())
        }
    }
}
