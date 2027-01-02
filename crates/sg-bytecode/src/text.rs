//! The text form: what `Display` writes and [`assemble`] reads.
//!
//! ```text
//! function add params 2 length 2 near 5 far 0 feedback 1 strict
//!   0: Add r4, r2, r3, fb0
//!   1: Return r4
//! k0: "text"
//! k1: 1.5
//! k2: ffn
//! t0: k0/k0 -/k1
//! handler 0..1 -> 1 r4
//! ```
//! `k2` is the BigInt 255: its digits are hexadecimal. Jumps are written as the instruction they reach (`@12`). Nested functions are named by index and not written.
//! A tagged template (`t0`) is its parts: the constant of the string, or `-`, and that of how it was written.
use crate::func::{Const, Function, Handler, Part};
use crate::op::{Imm, Op, Operand};
use std::fmt::{self, Write as _};

pub(crate) fn write(f: &Function, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    let name = if f.name.is_empty() { "-" } else { &f.name };
    write!(out, "function {} params {} length {} near {} far {} feedback {}", name.replace(char::is_whitespace, "_"), f.params, f.length, f.near, f.far, f.feedback)?;
    out.write_str(if f.flags.strict { " strict" } else { "" })?;
    out.write_str(if f.flags.arrow { " arrow" } else { "" })?;
    out.write_str(if f.flags.this { " this" } else { "" })?;
    out.write_str(if f.flags.method { " method" } else { "" })?;
    out.write_str(if f.flags.class { " class" } else { "" })?;
    out.write_str(if f.flags.derived { " derived" } else { "" })?;
    out.write_str(if f.flags.new_target { " newtarget" } else { "" })?;
    out.write_str(if f.flags.rest { " rest" } else { "" })?;
    out.write_str(if f.flags.arguments { " arguments" } else { "" })?;
    out.write_str(if f.flags.mapped { " mapped" } else { "" })?;
    out.write_str(if f.flags.generator { " generator" } else { "" })?;
    out.write_str(if f.flags.async_fn { " async\n" } else { "\n" })?;
    for (pc, op) in f.code.iter().enumerate() {
        write!(out, "{pc:>4}: {}", op.name())?;
        let mut line = String::new();
        op.operands(|o| {
            line.push_str(if line.is_empty() { " " } else { ", " });
            let _ = match o {
                Operand::W(r) | Operand::R(r) | Operand::Window(r) => write!(line, "r{r}"),
                Operand::Argc(n) | Operand::Depth(n) => write!(line, "{n}"),
                Operand::Int8(i) => write!(line, "{i}"),
                Operand::Int32(i) => write!(line, "{i}"),
                Operand::Imm(v) => write!(line, "{}", v.name()),
                Operand::K(k) | Operand::Name(k) => write!(line, "k{k}"),
                Operand::FarK(k) => write!(line, "k{k}"),
                Operand::Fun(k) => write!(line, "f{k}"),
                Operand::Tpl(t) => write!(line, "t{t}"),
                Operand::Slot(n) => write!(line, "{n}"),
                Operand::Far(n) => write!(line, "far{n}"),
                Operand::Fb(n) => write!(line, "fb{n}"),
                Operand::Rel(_) | Operand::To(_) => write!(line, "@{}", op.target(pc).unwrap_or(-1)),
            };
        });
        writeln!(out, "{line}")?;
    }
    for (i, k) in f.consts.iter().enumerate() {
        match k {
            Const::Double(d) if d.is_nan() => writeln!(out, "k{i}: NaN")?,
            Const::Double(d) => writeln!(out, "k{i}: {d:?}")?,
            Const::BigInt(limbs) => {
                let (last, rest) = limbs.split_last().unwrap_or((&0, &[]));
                write!(out, "k{i}: {last:x}")?;
                for limb in rest.iter().rev() {
                    write!(out, "{limb:016x}")?;
                }
                out.write_str("n\n")?;
            }
            Const::Str(s) => {
                write!(out, "k{i}: \"")?;
                for &u in s.iter() {
                    match char::from_u32(u.into()) {
                        Some(c) if (' '..='~').contains(&c) && c != '"' && c != '\\' => out.write_char(c)?,
                        _ => write!(out, "\\u{u:04x}")?,
                    }
                }
                writeln!(out, "\"")?;
            }
        }
    }
    for (i, t) in f.templates.iter().enumerate() {
        write!(out, "t{i}:")?;
        for part in t {
            match part.cooked {
                Some(k) => write!(out, " k{k}/k{}", part.raw)?,
                None => write!(out, " -/k{}", part.raw)?,
            }
        }
        writeln!(out)?;
    }
    for h in &f.handlers {
        writeln!(out, "handler {}..{} -> {} r{}", h.start, h.end, h.target, h.value)?;
    }
    Ok(())
}

/// The line that could not be read, counted from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
}

/// Reads what `Display` writes. Nested functions and positions are not in the text, so they come back empty.
pub fn assemble(text: &str) -> Result<Function, ParseError> {
    let mut f = Function::default();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if !line.is_empty() {
            parse_line(&mut f, line).ok_or(ParseError { line: i + 1 })?;
        }
    }
    Ok(f)
}

fn parse_line(f: &mut Function, line: &str) -> Option<()> {
    if let Some(rest) = line.strip_prefix("function ") {
        let mut words = rest.split_whitespace();
        let name = words.next()?;
        f.name = if name == "-" { String::new() } else { name.to_owned() };
        while let Some(word) = words.next() {
            match word {
                "params" => f.params = words.next()?.parse().ok()?,
                "length" => f.length = words.next()?.parse().ok()?,
                "near" => f.near = words.next()?.parse().ok()?,
                "far" => f.far = words.next()?.parse().ok()?,
                "feedback" => f.feedback = words.next()?.parse().ok()?,
                "strict" => f.flags.strict = true,
                "arrow" => f.flags.arrow = true,
                "this" => f.flags.this = true,
                "method" => f.flags.method = true,
                "class" => f.flags.class = true,
                "derived" => f.flags.derived = true,
                "newtarget" => f.flags.new_target = true,
                "rest" => f.flags.rest = true,
                "arguments" => f.flags.arguments = true,
                "mapped" => f.flags.mapped = true,
                "generator" => f.flags.generator = true,
                "async" => f.flags.async_fn = true,
                _ => return None,
            }
        }
        return Some(());
    }
    if let Some(rest) = line.strip_prefix("handler ") {
        let (range, rest) = rest.split_once(" -> ")?;
        let (start, end) = range.split_once("..")?;
        let (target, value) = rest.split_once(" r")?;
        f.handlers.push(Handler { start: start.parse().ok()?, end: end.parse().ok()?, target: target.parse().ok()?, value: value.parse().ok()?, is_finally: false });
        return Some(());
    }
    let (head, rest) = line.split_once(':')?;
    let rest = rest.trim();
    if let Some(k) = head.strip_prefix('k') {
        if k.parse() != Ok(f.consts.len()) {
            return None;
        }
        f.consts.push(match rest.strip_prefix('"') {
            Some(s) => Const::Str(parse_string(s.strip_suffix('"')?)?.into()),
            None => match rest.strip_suffix('n') {
                Some(digits) => Const::BigInt(parse_limbs(digits)?.into()),
                None => Const::Double(rest.parse().ok()?),
            },
        });
        return Some(());
    }
    if let Some(t) = head.strip_prefix('t') {
        if t.parse() != Ok(f.templates.len()) {
            return None;
        }
        f.templates.push(rest.split_whitespace().map(parse_part).collect::<Option<_>>()?);
        return Some(());
    }
    let pc = f.code.len();
    if head.parse() != Ok(pc) {
        return None;
    }
    let (name, args) = rest.split_once(' ').unwrap_or((rest, ""));
    let mut args = args.split(',').map(str::trim).filter(|a| !a.is_empty());
    let op = Op::build(name, |role| parse_operand(role, args.next()?, pc))?;
    if args.next().is_some() {
        return None;
    }
    f.code.push(op);
    Some(())
}

fn parse_part(s: &str) -> Option<Part> {
    let constant = |s: &str| -> Option<u16> { s.strip_prefix('k')?.parse().ok() };
    let (cooked, raw) = s.split_once('/')?;
    Some(Part { cooked: if cooked == "-" { None } else { Some(constant(cooked)?) }, raw: constant(raw)? })
}

fn parse_operand(role: &str, s: &str, pc: usize) -> Option<Operand> {
    fn num<T: std::str::FromStr>(s: &str, prefix: &str) -> Option<T> {
        s.strip_prefix(prefix)?.parse().ok()
    }
    Some(match role {
        "W" => Operand::W(num(s, "r")?),
        "R" => Operand::R(num(s, "r")?),
        "Window" => Operand::Window(num(s, "r")?),
        "Argc" => Operand::Argc(num(s, "")?),
        "Depth" => Operand::Depth(num(s, "")?),
        "Int8" => Operand::Int8(num(s, "")?),
        "Int32" => Operand::Int32(num(s, "")?),
        "Imm" => Operand::Imm(Imm::ALL.into_iter().find(|v| v.name() == s)?),
        "K" => Operand::K(num(s, "k")?),
        "Name" => Operand::Name(num(s, "k")?),
        "FarK" => Operand::FarK(num(s, "k")?),
        "Fun" => Operand::Fun(num(s, "f")?),
        "Tpl" => Operand::Tpl(num(s, "t")?),
        "Slot" => Operand::Slot(num(s, "")?),
        "Far" => Operand::Far(num(s, "far")?),
        "Fb" => Operand::Fb(num(s, "fb")?),
        "To" => Operand::To(num(s, "@")?),
        "Rel" => Operand::Rel(i16::try_from(num::<i64>(s, "@")? - pc as i64 - 1).ok()?),
        _ => return None,
    })
}

fn parse_limbs(digits: &str) -> Option<Vec<u64>> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut limbs = Vec::new();
    for limb in digits.as_bytes().rchunks(16) {
        limbs.push(u64::from_str_radix(std::str::from_utf8(limb).ok()?, 16).ok()?);
    }
    while limbs.last() == Some(&0) {
        limbs.pop();
    }
    Some(limbs)
}

fn parse_string(mut s: &str) -> Option<Vec<u16>> {
    let mut out = Vec::new();
    while let Some(c) = s.chars().next() {
        if let Some(rest) = s.strip_prefix("\\u") {
            // `from_str_radix` alone would take a sign for a digit.
            let digits = rest.get(..4).filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()))?;
            out.push(u16::from_str_radix(digits, 16).ok()?);
            s = &rest[4..];
        } else {
            out.push(u16::try_from(u32::from(c)).ok()?);
            s = &s[c.len_utf8()..];
        }
    }
    Some(out)
}
