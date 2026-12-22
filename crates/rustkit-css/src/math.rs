//! The math functions of css-values-4 §10, for every property: one evaluator
//! that knows a value's type, so `calc(1px + 1)` is refused and
//! `calc(1px * atan2(1, 1) / 1rad)` is a length.
//!
//! `calc() min() max() clamp() round() mod() rem() abs() sign() sin() cos()
//! tan() asin() acos() atan() atan2() pow() sqrt() hypot() log() exp()` and
//! the constants `pi e infinity -infinity nan`.
//!
//! A length stays unresolved: `min()`, `max()` and `clamp()` are [`Length`]
//! trees and a sum is a [`CalcSum`](crate::CalcSum). A function that needs one
//! number (`hypot(3em, 4em)`) takes lengths of the same unit; across units
//! (`hypot(1em, 3px)`) it needs the font size and is refused.

use crate::{bounded_math, fold_min_max, math_add, math_scale, Length, MATH_MAX_ARGS, MATH_MAX_NESTING};

/// What a math function comes to. A number may be NaN or infinite; the
/// property that takes it holds it in range.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Number(f64),
    /// Degrees.
    Angle(f64),
    /// Seconds.
    Time(f64),
    /// A length, a percentage or a mix of both.
    Length(Length),
}

/// The value of `value` when it is one math function call, whole.
pub fn evaluate(value: &str) -> Option<Value> {
    let value = value.trim();
    if !value.ends_with(')')
        || !value.starts_with(|c: char| c.is_ascii_alphabetic() || c == '-')
        || crate::nesting_depth(value) > MATH_MAX_NESTING
    {
        return None;
    }
    let lower;
    let text = if value.bytes().any(|b| b.is_ascii_uppercase()) {
        lower = value.to_ascii_lowercase();
        &lower
    } else {
        value
    };
    let mut p = Parser { text, at: 0 };
    let v = p.atom()?;
    p.space()?;
    (p.at == text.len()).then_some(v)
}

/// A math function that comes to a number, held in `f32`'s range; NaN is 0 at
/// the top of a calculation (css-values-4 §10.9.1).
pub fn number(value: &str) -> Option<f32> {
    match evaluate(value)? {
        Value::Number(n) => Some(finite(n)),
        _ => None,
    }
}

/// A math function where an `<integer>` goes: its number rounded, a half
/// upwards (css-values-4 §10.9).
pub fn integer(value: &str) -> Option<i32> {
    number(value).map(|n| (n + 0.5).floor() as i32)
}

/// A math function that comes to an angle, in degrees.
pub fn degrees(value: &str) -> Option<f32> {
    match evaluate(value)? {
        Value::Angle(n) => Some(finite(n)),
        _ => None,
    }
}

/// A math function that comes to a time, in seconds.
pub fn seconds(value: &str) -> Option<f32> {
    match evaluate(value)? {
        Value::Time(n) => Some(finite(n)),
        _ => None,
    }
}

fn finite(n: f64) -> f32 {
    if n.is_nan() { 0.0 } else { (n as f32).clamp(-f32::MAX, f32::MAX) }
}

/// A value of one unit: what a function of numbers can be applied to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Number,
    Deg,
    Sec,
    Px,
    Percent,
    Em,
    Rem,
    Vw,
    Vh,
    Vmin,
    Vmax,
}

const UNITS: [Unit; 11] = [
    Unit::Number,
    Unit::Deg,
    Unit::Sec,
    Unit::Px,
    Unit::Percent,
    Unit::Em,
    Unit::Rem,
    Unit::Vw,
    Unit::Vh,
    Unit::Vmin,
    Unit::Vmax,
];

impl Unit {
    fn of(self, n: f64) -> Value {
        let l = n as f32;
        Value::Length(match self {
            Unit::Number => return Value::Number(n),
            Unit::Deg => return Value::Angle(n),
            Unit::Sec => return Value::Time(n),
            Unit::Px => Length::Px(l),
            Unit::Percent => Length::Percent(l),
            Unit::Em => Length::Em(l),
            Unit::Rem => Length::Rem(l),
            Unit::Vw => Length::Vw(l),
            Unit::Vh => Length::Vh(l),
            Unit::Vmin => Length::Vmin(l),
            Unit::Vmax => Length::Vmax(l),
        })
    }
}

impl Value {
    /// The value as so many of one unit; `None` for a sum or a comparison.
    fn single(&self) -> Option<(Unit, f64)> {
        let (unit, n) = match self {
            Value::Number(n) => return Some((Unit::Number, *n)),
            Value::Angle(n) => return Some((Unit::Deg, *n)),
            Value::Time(n) => return Some((Unit::Sec, *n)),
            Value::Length(l) => match l {
                Length::Px(n) => (Unit::Px, n),
                Length::Percent(n) => (Unit::Percent, n),
                Length::Em(n) => (Unit::Em, n),
                Length::Rem(n) => (Unit::Rem, n),
                Length::Vw(n) => (Unit::Vw, n),
                Length::Vh(n) => (Unit::Vh, n),
                Length::Vmin(n) => (Unit::Vmin, n),
                Length::Vmax(n) => (Unit::Vmax, n),
                _ => return None,
            },
        };
        Some((unit, f64::from(*n)))
    }
}

/// `args` as numbers of the one unit they share.
fn shared(args: &[Value]) -> Option<(Unit, Vec<f64>)> {
    let unit = args.first()?.single()?.0;
    let n = args
        .iter()
        .map(|a| a.single().filter(|(u, _)| *u == unit).map(|(_, n)| n))
        .collect::<Option<Vec<_>>>()?;
    Some((unit, n))
}

fn lengths(args: Vec<Value>) -> Option<Vec<Length>> {
    args.into_iter()
        .map(|a| match a {
            Value::Length(l) => Some(l),
            _ => None,
        })
        .collect()
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    /// Skips white space and comments; whether there was white space. `None`
    /// for a comment left open.
    fn space(&mut self) -> Option<bool> {
        let mut any = false;
        loop {
            let rest = &self.text[self.at..];
            if rest.starts_with([' ', '\t', '\n', '\r', '\u{c}']) {
                any = true;
                self.at += 1;
            } else if let Some(comment) = rest.strip_prefix("/*") {
                self.at += comment.find("*/")? + 4;
            } else {
                return Some(any);
            }
        }
    }

    /// `product ( S ('+' | '-') S product )*`. A loop, not a recursion per
    /// term: a sum is as long as its author makes it.
    fn sum(&mut self) -> Option<Value> {
        let mut acc = self.product()?;
        loop {
            let spaced = self.space()?;
            let sign = match self.peek() {
                Some(b'+') => 1.0,
                Some(b'-') => -1.0,
                _ => return Some(acc),
            };
            self.at += 1;
            // Without white space on both sides `10px -5px` is two values.
            if !spaced || !self.space()? {
                return None;
            }
            acc = match (acc, self.product()?) {
                (Value::Number(a), Value::Number(b)) => Value::Number(a + f64::from(sign) * b),
                (Value::Angle(a), Value::Angle(b)) => Value::Angle(a + f64::from(sign) * b),
                (Value::Time(a), Value::Time(b)) => Value::Time(a + f64::from(sign) * b),
                (Value::Length(a), Value::Length(b)) => Value::Length(math_add(a, b, sign)?),
                _ => return None,
            };
        }
    }

    /// `atom ( ('*' | '/') atom )*`, where units multiply and cancel and one
    /// at most is left: `10px / 2px` is a number, `10px * 2px` is nothing.
    fn product(&mut self) -> Option<Value> {
        let first = self.atom()?;
        let (mut k, mut powers, mut by_zero) = (1.0f64, [0i32; UNITS.len()], false);
        // The one factor that is not of a single unit.
        let mut mixed: Option<Length> = None;
        let mut next = Some((first, false));
        while let Some((factor, divides)) = next {
            match factor.single() {
                // What a percentage is of may be zero or not known yet.
                Some((Unit::Percent, _)) if divides => return None,
                Some((unit, n)) if divides => {
                    by_zero |= n == 0.0;
                    k /= n;
                    powers[unit as usize] -= 1;
                }
                Some((unit, n)) => {
                    k *= n;
                    powers[unit as usize] += 1;
                }
                None if divides || mixed.is_some() => return None,
                None => {
                    let Value::Length(l) = factor else { return None };
                    mixed = Some(l);
                }
            }
            self.space()?;
            next = match self.peek() {
                Some(op @ (b'*' | b'/')) => {
                    self.at += 1;
                    Some((self.atom()?, op == b'/'))
                }
                _ => None,
            };
        }
        powers[Unit::Number as usize] = 0;
        let left = powers.iter().map(|p| p.unsigned_abs()).sum::<u32>();
        let value = match (left, mixed) {
            // Held to what an f32 can be, so a term that is 0 stays 0.
            (0, Some(l)) => Value::Length(math_scale(l, k.clamp(-f64::from(f32::MAX), f64::from(f32::MAX)) as f32)?),
            (0, None) => Value::Number(k),
            (1, None) => UNITS[powers.iter().position(|p| *p == 1)?].of(k),
            _ => return None,
        };
        // Refused as it always was; Chrome's answer is not measured yet.
        (!by_zero || !matches!(value, Value::Length(_))).then_some(value)
    }

    fn atom(&mut self) -> Option<Value> {
        self.space()?;
        let c = self.peek()?;
        let after = self.text.as_bytes().get(self.at + 1).copied();
        if c == b'(' {
            self.at += 1;
            let v = self.sum()?;
            self.close()?;
            return Some(v);
        }
        if c.is_ascii_digit() || c == b'.' || (matches!(c, b'+' | b'-') && after.is_some_and(|a| a.is_ascii_digit() || a == b'.')) {
            return self.dimension();
        }
        let word = self.word();
        if self.peek() != Some(b'(') {
            return Some(Value::Number(match word {
                "pi" => std::f64::consts::PI,
                "e" => std::f64::consts::E,
                "infinity" => f64::INFINITY,
                "-infinity" => f64::NEG_INFINITY,
                "nan" => f64::NAN,
                _ => return None,
            }));
        }
        self.at += 1;
        if word == "round" {
            return self.round();
        }
        let mut args = Vec::new();
        loop {
            args.push(self.sum()?);
            if args.len() > MATH_MAX_ARGS {
                return None;
            }
            if !self.comma()? {
                break;
            }
        }
        self.close()?;
        apply(word, args)
    }

    /// Takes a `,` if one is next.
    fn comma(&mut self) -> Option<bool> {
        self.space()?;
        let comma = self.peek() == Some(b',');
        self.at += usize::from(comma);
        Some(comma)
    }

    fn close(&mut self) -> Option<()> {
        self.space()?;
        (self.peek()? == b')').then(|| self.at += 1)
    }

    /// The name at this place, as far as it goes.
    fn word(&mut self) -> &'a str {
        let start = self.at;
        while self.peek().is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
            self.at += 1;
        }
        &self.text[start..self.at]
    }

    /// `[+-]? (digits [. digits] | . digits) [e [+-] digits]` and its unit.
    fn dimension(&mut self) -> Option<Value> {
        let bytes = self.text.as_bytes();
        let digits = |at: &mut usize| {
            let start = *at;
            while bytes.get(*at).is_some_and(u8::is_ascii_digit) {
                *at += 1;
            }
            *at > start
        };
        let start = self.at;
        let mut at = start + usize::from(matches!(bytes[start], b'+' | b'-'));
        let whole = digits(&mut at);
        if bytes.get(at) == Some(&b'.') {
            at += 1;
            if !digits(&mut at) {
                return None;
            }
        } else if !whole {
            return None;
        }
        // `1e3` is a number and `1em` a dimension.
        if bytes.get(at) == Some(&b'e') {
            let mut end = at + 1 + usize::from(matches!(bytes.get(at + 1), Some(b'+' | b'-')));
            if digits(&mut end) {
                at = end;
            }
        }
        let max = f64::from(f32::MAX);
        let n = self.text[start..at].parse::<f64>().ok()?.clamp(-max, max);
        self.at = at;
        if self.peek() == Some(b'%') {
            self.at += 1;
            return Some(Unit::Percent.of(n));
        }
        Some(match crate::viewport_unit_alias(self.word()) {
            "" => Value::Number(n),
            "deg" => Value::Angle(n),
            "rad" => Value::Angle(n.to_degrees()),
            "grad" => Value::Angle(n * 0.9),
            "turn" => Value::Angle(n * 360.0),
            "s" => Value::Time(n),
            "ms" => Value::Time(n / 1000.0),
            "px" => Unit::Px.of(n),
            "em" => Unit::Em.of(n),
            "rem" => Unit::Rem.of(n),
            "vw" => Unit::Vw.of(n),
            "vh" => Unit::Vh.of(n),
            "vmin" => Unit::Vmin.of(n),
            "vmax" => Unit::Vmax.of(n),
            unit => Value::Length(crate::cq_unit_sum(n as f32, unit)?.into_length()),
        })
    }

    /// `round( <strategy>?, A, B? )` after its parenthesis. Without `B` it
    /// rounds a number to an integer.
    fn round(&mut self) -> Option<Value> {
        self.space()?;
        let start = self.at;
        let how = match self.word() {
            "nearest" => Step::Nearest,
            "up" => Step::Up,
            "down" => Step::Down,
            "to-zero" => Step::ToZero,
            _ => {
                self.at = start;
                Step::Nearest
            }
        };
        if self.at != start && !self.comma()? {
            return None;
        }
        let a = self.sum()?;
        let b = if self.comma()? { Some(self.sum()?) } else { None };
        self.close()?;
        match (a, b) {
            (Value::Number(a), None) => Some(Value::Number(step(how, a, 1.0))),
            (_, None) => None,
            (a, Some(b)) => stepped(how, &[a, b]),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Nearest,
    Up,
    Down,
    ToZero,
    Mod,
    Rem,
}

fn stepped(how: Step, args: &[Value]) -> Option<Value> {
    let (unit, n) = shared(args)?;
    let [a, b] = n[..] else { return None };
    Some(unit.of(step(how, a, b)))
}

/// `round()`, `mod()` and `rem()` on numbers. An infinite step has the answers
/// of css-values-4 §10.3.1.
fn step(how: Step, a: f64, b: f64) -> f64 {
    if b.is_infinite() && a.is_finite() {
        return match how {
            Step::Mod if a != 0.0 && (a < 0.0) != (b < 0.0) => f64::NAN,
            Step::Mod | Step::Rem => a,
            Step::Up if a > 0.0 => f64::INFINITY,
            Step::Down if a < 0.0 => f64::NEG_INFINITY,
            _ => 0.0,
        };
    }
    let steps = a / b.abs();
    match how {
        Step::Mod => a - b * (a / b).floor(),
        Step::Rem => a % b,
        // A half goes up, towards positive infinity.
        Step::Nearest => (steps + 0.5).floor() * b.abs(),
        Step::Up => steps.ceil() * b.abs(),
        Step::Down => steps.floor() * b.abs(),
        Step::ToZero => steps.trunc() * b.abs(),
    }
}

fn apply(name: &str, mut args: Vec<Value>) -> Option<Value> {
    match name {
        "calc" | "-webkit-calc" => {
            let v = args.pop()?;
            return args.is_empty().then_some(v);
        }
        "min" | "max" | "clamp" if matches!(args[0], Value::Length(_)) => {
            let args = lengths(args)?;
            return Some(Value::Length(if name == "clamp" {
                let [lo, v, hi] = <[Length; 3]>::try_from(args).ok()?;
                bounded_math(Length::Clamp(Box::new((lo, v, hi))))?
            } else {
                fold_min_max(args, name == "min")?
            }));
        }
        "abs" => {
            let [v] = <[Value; 1]>::try_from(args).ok()?;
            return Some(match (v.single(), v) {
                (Some((unit, n)), _) => unit.of(n.abs()),
                (None, Value::Length(l)) => {
                    let negated = math_scale(l.clone(), -1.0)?;
                    Value::Length(fold_min_max(vec![l, negated], false)?)
                }
                _ => return None,
            });
        }
        "mod" => return stepped(Step::Mod, &args),
        "rem" => return stepped(Step::Rem, &args),
        _ => {}
    }
    let (unit, n) = shared(&args)?;
    let number = unit == Unit::Number;
    Some(match (name, &n[..]) {
        ("min" | "max", n) if n.iter().any(|n| n.is_nan()) => unit.of(f64::NAN),
        ("min", n) => unit.of(n.iter().copied().fold(f64::INFINITY, f64::min)),
        ("max", n) => unit.of(n.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
        ("clamp", n @ [lo, v, hi]) => {
            let nan = n.iter().any(|n| n.is_nan());
            // The minimum wins over a smaller maximum.
            unit.of(if nan { f64::NAN } else { v.min(*hi).max(*lo) })
        }
        ("sign", [n]) => Value::Number(if *n == 0.0 || n.is_nan() { *n } else { n.signum() }),
        ("hypot", n) => unit.of(n.iter().fold(0.0f64, |a, b| a.hypot(*b))),
        // Which way a percentage of something unknown points is not known.
        ("atan2", [y, x]) if unit != Unit::Percent => Value::Angle(y.atan2(*x).to_degrees()),
        ("sin", [n]) => Value::Number(turn(unit, *n)?.0),
        ("cos", [n]) => Value::Number(turn(unit, *n)?.1),
        ("tan", [n]) => {
            let (sin, cos) = turn(unit, *n)?;
            Value::Number(sin / cos)
        }
        ("asin", [n]) if number => Value::Angle(n.asin().to_degrees()),
        ("acos", [n]) if number => Value::Angle(n.acos().to_degrees()),
        ("atan", [n]) if number => Value::Angle(n.atan().to_degrees()),
        ("pow", [a, b]) if number => Value::Number(a.powf(*b)),
        ("sqrt", [n]) if number => Value::Number(n.sqrt()),
        ("exp", [n]) if number => Value::Number(n.exp()),
        ("log", [n]) if number => Value::Number(n.ln()),
        ("log", [n, base]) if number => Value::Number(n.ln() / base.ln()),
        _ => return None,
    })
}

/// The sine and cosine of an angle, or of a number of radians. Exact at each
/// quarter turn of an angle, so `cos(90deg)` is 0.
fn turn(unit: Unit, n: f64) -> Option<(f64, f64)> {
    match unit {
        Unit::Number => Some(n.sin_cos()),
        Unit::Deg => Some(match n.rem_euclid(360.0) {
            0.0 => (0.0, 1.0),
            90.0 => (1.0, 0.0),
            180.0 => (0.0, -1.0),
            270.0 => (-1.0, 0.0),
            n => n.to_radians().sin_cos(),
        }),
        _ => None,
    }
}
