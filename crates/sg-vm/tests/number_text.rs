//! The text of a number against the way it was made before, which works with strings from end to end.
use sg_vm::number_to_string;
use std::fmt::Write as _;

/// As sg-vm made the text of a number until 2026-12.
fn reference(d: f64) -> String {
    if d.is_nan() {
        return "NaN".to_owned();
    }
    if d.is_infinite() {
        return if d > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    if d == 0.0 {
        return "0".to_owned();
    }
    // The shortest digits that read back as `d`: "d.ddde±x".
    let text = format!("{:e}", d.abs());
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let digits = even_at_a_tie(d.abs(), digits, exponent);
    let k = digits.len() as i32;
    let n = exponent.parse::<i32>().unwrap_or(0) + 1;
    let mut out = String::new();
    if d < 0.0 {
        out.push('-');
    }
    if k <= n && n <= 21 {
        out.push_str(&digits);
        (k..n).for_each(|_| out.push('0'));
    } else if 0 < n && n <= 21 {
        let (whole, part) = digits.split_at(n as usize);
        let _ = write!(out, "{whole}.{part}");
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        (n..0).for_each(|_| out.push('0'));
        out.push_str(&digits);
    } else {
        let (first, rest) = digits.split_at(1);
        out.push_str(first);
        if !rest.is_empty() {
            let _ = write!(out, ".{rest}");
        }
        let _ = write!(out, "e{}{}", if n > 0 { '+' } else { '-' }, (n - 1).abs());
    }
    out
}

/// `digits` are the shortest that read back as `d`, with the decimal exponent `exponent` of the first. Where `d` lies
/// exactly half way between two such runs of digits, V8 writes the one whose last digit is even, and the formatter
/// that made `digits` the upper one. The answer is the run to write.
fn even_at_a_tie(d: f64, digits: String, exponent: &str) -> String {
    let k = digits.len();
    // `d` to one digit more. Only a number that is exactly its shortest digits and a five can be half way.
    let longer = format!("{:.*e}", k, d);
    let (mantissa, longer_exponent) = longer.split_once('e').unwrap_or((&longer, "0"));
    if !mantissa.ends_with('5') || longer_exponent != exponent {
        return digits;
    }
    // Rounded to that length it ends in a five; exactly so only if every digit after is a zero. A double has at
    // most 767 significant digits.
    let exact = format!("{:.800e}", d);
    let all: String = exact.split_once('e').map_or("", |(m, _)| m).chars().filter(|c| *c != '.').collect();
    if all.len() <= k + 1 || all.as_bytes()[k] != b'5' || all.bytes().skip(k + 1).any(|b| b != b'0') {
        return digits;
    }
    let below = &all[..k];
    let last = below.as_bytes()[k - 1];
    let reads_back = |run: &str| format!("{}e{}", run, exponent.parse::<i32>().unwrap_or(0) - (k as i32 - 1)).parse::<f64>() == Ok(d);
    if (last - b'0') % 2 == 0 && reads_back(below) {
        below.to_owned()
    } else {
        digits
    }
}

/// Every number of a set, both signs, against the reference.
fn check(what: &str, numbers: impl Iterator<Item = f64>) {
    let mut seen = 0;
    for d in numbers {
        for d in [d, -d] {
            assert_eq!(number_to_string(d), reference(d), "{what}: bits {:016x}", d.to_bits());
        }
        seen += 1;
    }
    assert!(seen > 1_000, "{what}: only {seen}");
}

/// Numbers that look random and are the same in every run (xorshift).
fn random(count: usize) -> impl Iterator<Item = u64> {
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    std::iter::repeat_with(move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    })
    .take(count)
}

/// A whole number of any length up to 2^64.
fn any_length(r: u64) -> f64 {
    (r >> (r % 64)) as f64
}

/// A number a program could write, with a few decimals.
fn decimal(r: u64) -> f64 {
    ((r >> 8) % 100_000_000) as f64 / [1e1, 1e2, 1e3, 1e5, 1e7, 1e10, 1e22][(r % 7) as usize]
}

/// A number whose digits end soon after the shortest ones do.
fn nearly_two_texts(r: u64) -> f64 {
    ((r >> 11) | (1 << 52)) as f64 * [0.5, 0.25, 0.125, 16.0, 32.0, 1024.0][(r % 6) as usize]
}

/// A double and the ones next to it.
fn around(d: f64) -> [f64; 5] {
    let bits = d.to_bits();
    [bits, bits.saturating_sub(2), bits.saturating_sub(1), bits + 1, bits + 2].map(f64::from_bits)
}

#[test]
fn any_bits_give_the_text_they_gave_before() {
    check("any bits", random(200_000).map(f64::from_bits));
}

#[test]
fn powers_and_what_is_next_to_them_give_the_text_they_gave_before() {
    let twos = (0..52).map(|e| f64::from_bits(1 << e)).chain((1..2047).map(|e| f64::from_bits(e << 52)));
    check("powers of two", twos.flat_map(around));
    check("powers of ten", (-323..309).map(|e| format!("1e{e}").parse().unwrap()).flat_map(around));
}

#[test]
fn whole_numbers_give_the_text_they_gave_before() {
    check("from 0", (0..20_000).map(f64::from));
    // Every length up to 2^64, so on both sides of 2^53.
    check("every length", random(100_000).map(any_length));
    check("near 2^53", (0..4_000u32).map(|i| 9_007_199_254_738_992.0 + f64::from(i)));
}

#[test]
fn decimals_give_the_text_they_gave_before() {
    check("decimals", random(100_000).map(decimal));
}

/// Where a number lies half way between the two shortest texts, the last digit is the even one. It takes a number
/// whose digits end soon after, which random bits hardly ever make.
#[test]
fn numbers_half_way_between_two_texts_give_the_text_they_gave_before() {
    let mut ties = 0;
    let numbers = random(60_000).map(nearly_two_texts);
    check(
        "half way",
        numbers.inspect(|d| {
            let digits = |d: f64| format!("{d:e}");
            ties += usize::from(even_at_a_tie(*d, plain(&digits(*d)), exponent(&digits(*d))) != plain(&digits(*d)));
        }),
    );
    assert!(ties > 1_000, "only {ties} of them were half way");
}

/// The same over some millions: `cargo test --release -p sg-vm --test number_text -- --ignored`.
#[test]
#[ignore = "takes minutes without optimizations"]
fn millions_of_numbers_give_the_text_they_gave_before() {
    check("any bits", random(3_000_000).map(f64::from_bits));
    check("every length", random(1_000_000).map(any_length));
    check("decimals", random(1_000_000).map(decimal));
    check("half way", random(1_000_000).map(nearly_two_texts));
}

fn plain(text: &str) -> String {
    text.split('e').next().unwrap().replace('.', "")
}

fn exponent(text: &str) -> &str {
    text.split('e').nth(1).unwrap()
}
