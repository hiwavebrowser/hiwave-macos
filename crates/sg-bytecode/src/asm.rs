//! Emitting code with labels.
use crate::func::{Const, EvalSite, Function, Handler, Part, Position};
use crate::op::Op;
use std::collections::HashMap;
use std::rc::Rc;

/// A place in the code, bound once and jumped to from anywhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Label(usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsmError {
    /// A compare-and-branch reaches 32 767 instructions; compile again without them.
    JumpTooFar,
    /// A label was used and never bound.
    Unbound,
    /// More than 65 535 constants, functions, templates or feedback slots, or 2^32 instructions.
    TooLarge,
}

/// Builds one function's code and tables.
#[derive(Default)]
pub struct Assembler {
    function: Function,
    labels: Vec<Option<u32>>,
    /// Jumps to patch: the instruction and its label.
    jumps: Vec<(usize, Label)>,
    handlers: Vec<(Label, Label, Label, u8, bool)>,
    strings: HashMap<Rc<[u16]>, u16>,
    doubles: HashMap<u64, u16>,
    bigints: HashMap<Rc<[u64]>, u16>,
    /// The constants past the short index, in order: constant `FAR_FIRST + i` of the finished function. Only the
    /// values of literals come here, once [`NEAR_VALUES`] constants have a short index.
    far: Vec<Const>,
    far_strings: HashMap<Rc<[u16]>, u32>,
    far_doubles: HashMap<u64, u32>,
    /// True once an in-place call/construct has been emitted, which can dirty frame registers past `near`.
    has_inline_call: bool,
}

/// The first constant index a short operand does not hold.
const FAR_FIRST: usize = 1 << 16;
/// Constants with a short index before the value of a literal is put past it: the rest of the short indices are
/// kept for names, which instructions hold in a short operand only. A function that carries its data as one
/// literal still has the names that the code after it uses.
const NEAR_VALUES: usize = 1 << 15;

fn index(len: usize) -> Result<u16, AsmError> {
    u16::try_from(len).map_err(|_| AsmError::TooLarge)
}

impl Assembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// The next instruction's index.
    pub fn pc(&self) -> usize {
        self.function.code.len()
    }

    pub fn label(&mut self) -> Label {
        self.labels.push(None);
        Label(self.labels.len() - 1)
    }

    /// Binds `label` to the next instruction. Panics if it is bound.
    pub fn bind(&mut self, label: Label) {
        let slot = &mut self.labels[label.0];
        assert!(slot.is_none(), "label bound twice");
        *slot = Some(self.function.code.len() as u32);
    }

    pub fn emit(&mut self, op: Op) {
        if matches!(op, Op::Call { .. } | Op::Construct { .. } | Op::ConstructAs { .. }) {
            self.has_inline_call = true;
        }
        self.function.code.push(op);
    }

    pub fn has_inline_call(&self) -> bool {
        self.has_inline_call
    }

    /// Emits a jump whose target field is replaced by where `label` ends up.
    pub fn jump(&mut self, op: Op, label: Label) {
        assert!(op.target(0).is_some(), "{} is not a jump", op.name());
        self.jumps.push((self.pc(), label));
        self.emit(op);
    }

    pub fn eval_site(&mut self, site: EvalSite) -> Result<u16, AsmError> {
        let idx = index(self.function.eval_sites.len())?;
        self.function.eval_sites.push(site);
        Ok(idx)
    }

    pub fn feedback(&mut self) -> Result<u16, AsmError> {
        let slot = self.function.feedback;
        if slot == crate::SHARED_FEEDBACK {
            return Ok(slot);
        }
        self.function.feedback = slot + 1;
        Ok(slot)
    }

    pub fn string(&mut self, s: &[u16]) -> Result<u16, AsmError> {
        if let Some(&k) = self.strings.get(s) {
            return Ok(k);
        }
        let k = index(self.function.consts.len())?;
        let s: Rc<[u16]> = s.into();
        self.function.consts.push(Const::Str(s.clone()));
        self.strings.insert(s, k);
        Ok(k)
    }

    /// The constant `s` as the value of a literal, for `LoadConst` or, past the short index, `LoadConstFar`.
    pub fn string_value(&mut self, s: &[u16]) -> Result<u32, AsmError> {
        if let Some(&k) = self.strings.get(s) {
            return Ok(u32::from(k));
        }
        if self.function.consts.len() < NEAR_VALUES {
            return self.string(s).map(u32::from);
        }
        if let Some(&k) = self.far_strings.get(s) {
            return Ok(k);
        }
        let k = u32::try_from(FAR_FIRST + self.far.len()).map_err(|_| AsmError::TooLarge)?;
        let s: Rc<[u16]> = s.into();
        self.far.push(Const::Str(s.clone()));
        self.far_strings.insert(s, k);
        Ok(k)
    }

    /// As [`Assembler::string_value`], for a number.
    pub fn double_value(&mut self, d: f64) -> Result<u32, AsmError> {
        if let Some(&k) = self.doubles.get(&d.to_bits()) {
            return Ok(u32::from(k));
        }
        if self.function.consts.len() < NEAR_VALUES {
            return self.double(d).map(u32::from);
        }
        if let Some(&k) = self.far_doubles.get(&d.to_bits()) {
            return Ok(k);
        }
        let k = u32::try_from(FAR_FIRST + self.far.len()).map_err(|_| AsmError::TooLarge)?;
        self.far.push(Const::Double(d));
        self.far_doubles.insert(d.to_bits(), k);
        Ok(k)
    }

    pub fn double(&mut self, d: f64) -> Result<u16, AsmError> {
        if let Some(&k) = self.doubles.get(&d.to_bits()) {
            return Ok(k);
        }
        let k = index(self.function.consts.len())?;
        self.function.consts.push(Const::Double(d));
        self.doubles.insert(d.to_bits(), k);
        Ok(k)
    }

    /// The BigInt with these limbs, as [`Const::BigInt`] has them.
    pub fn bigint(&mut self, limbs: Rc<[u64]>) -> Result<u16, AsmError> {
        if let Some(&k) = self.bigints.get(&limbs) {
            return Ok(k);
        }
        let k = index(self.function.consts.len())?;
        self.function.consts.push(Const::BigInt(limbs.clone()));
        self.bigints.insert(limbs, k);
        Ok(k)
    }

    pub fn function(&mut self, f: Rc<Function>) -> Result<u16, AsmError> {
        let k = index(self.function.functions.len())?;
        self.function.functions.push(f);
        Ok(k)
    }

    /// The strings of one tagged template. Every template is one of its own, whatever strings it has.
    pub fn template(&mut self, parts: Box<[Part]>) -> Result<u16, AsmError> {
        let t = index(self.function.templates.len())?;
        self.function.templates.push(parts);
        Ok(t)
    }

    /// Protects `start..end`. Call for inner ranges first.
    pub fn handler(&mut self, start: Label, end: Label, target: Label, value: u8) {
        self.handlers.push((start, end, target, value, false));
    }

    /// Protects `start..end` with a `finally` handler that also runs while unwinding an uncatchable stop.
    pub fn finally_handler(&mut self, start: Label, end: Label, target: Label, value: u8) {
        self.handlers.push((start, end, target, value, true));
    }

    /// The instructions from here on come from this place in the source.
    pub fn position(&mut self, line: u32, column: u32) {
        let pc = self.pc() as u32;
        let positions = &mut self.function.positions;
        match positions.last_mut() {
            Some(last) if (last.line, last.column) == (line, column) => {}
            Some(last) if last.pc == pc => (last.line, last.column) = (line, column),
            _ => positions.push(Position { pc, line, column }),
        }
    }

    fn at(&self, label: Label) -> Result<u32, AsmError> {
        self.labels[label.0].ok_or(AsmError::Unbound)
    }

    /// Patches every jump. The caller fills in the name, parameters, flags and register counts.
    pub fn finish(mut self) -> Result<Function, AsmError> {
        u32::try_from(self.function.code.len()).map_err(|_| AsmError::TooLarge)?;
        if !self.far.is_empty() {
            // The constants past the short index follow the others, which are filled up to it with a number
            // that nothing names.
            self.function.consts.resize(FAR_FIRST, Const::Double(0.0));
            self.function.consts.append(&mut self.far);
        }
        for (pc, label) in std::mem::take(&mut self.jumps) {
            let target = self.at(label)?;
            let rel = i16::try_from(i64::from(target) - pc as i64 - 1);
            patch(&mut self.function.code[pc], target, rel.map_err(|_| AsmError::JumpTooFar))?;
        }
        for (start, end, target, value, is_finally) in std::mem::take(&mut self.handlers) {
            let handler = Handler { start: self.at(start)?, end: self.at(end)?, target: self.at(target)?, value, is_finally };
            if handler.start < handler.end {
                self.function.handlers.push(handler);
            }
        }
        // A position with no instruction after it describes nothing.
        let len = self.function.code.len();
        self.function.positions.retain(|p| (p.pc as usize) < len);
        Ok(self.function)
    }
}

fn patch(op: &mut Op, target: u32, rel: Result<i16, AsmError>) -> Result<(), AsmError> {
    match op {
        Op::Jump { to }
        | Op::Loop { to }
        | Op::JumpTrue { to, .. }
        | Op::JumpFalse { to, .. }
        | Op::JumpNullish { to, .. }
        | Op::JumpNotNullish { to, .. }
        | Op::JumpNotUndefined { to, .. }
        | Op::ForInNext { to, .. }
        | Op::IteratorStep { to, .. }
        | Op::Generator { to, .. }
        | Op::Suspend { to, .. }
        | Op::Await { to, .. } => *to = target,
        Op::JumpEq { to, .. }
        | Op::JumpNe { to, .. }
        | Op::JumpStrictEq { to, .. }
        | Op::JumpStrictNe { to, .. }
        | Op::JumpLt { to, .. }
        | Op::JumpLe { to, .. }
        | Op::JumpGt { to, .. }
        | Op::JumpGe { to, .. }
        | Op::JumpNotLt { to, .. }
        | Op::JumpNotLe { to, .. }
        | Op::JumpNotGt { to, .. }
        | Op::JumpNotGe { to, .. } => *to = rel?,
        _ => unreachable!("only jumps are recorded"),
    }
    Ok(())
}
