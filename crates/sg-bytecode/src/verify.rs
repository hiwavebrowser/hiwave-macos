//! What the interpreter and the later tiers may assume about code, checked once before it runs.
//!
//! Checked here, for a function and every function in it:
//! - every register an instruction names is in the frame, a call's window included;
//! - every constant, name, nested function, tagged template and feedback slot is in its table, and a name is a string;
//! - a tagged template has at least one part, and each part's constants are strings;
//! - every jump lands on an instruction, only `Loop` goes backwards, and the last instruction does not continue;
//! - every handler's range is not empty, its target is after it, and two ranges are apart or nested with the
//!   inner one first, so `Function::handler` finds the innermost one;
//! - positions are in the order of the code and inside it.
//!
//! Not checked, because only the running program knows: how many environments are open (`Depth`), how many slots
//! one has (`Slot`), and whether the register an instruction takes as an environment holds one (`LoadEnv`,
//! `StoreEnv`, `Closure`, `NewEnv`, `CopyEnv`). Whatever runs the code checks those each time, in every tier.
use crate::func::{Const, Function, Handler, MAX_BIGINT_LIMBS};
use crate::op::{Op, Operand};
use crate::NEAR;
use std::cmp::Reverse;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// No code, more than 256 near registers, or parameters that do not fit in them.
    Shape,
    Register,
    /// Out of range, or a `Jump` backwards or a `Loop` forwards (a back-edge that is not charged).
    Jump,
    /// The last instruction continues.
    FallsOff,
    Constant,
    /// A `Name` that is not a string.
    Name,
    Function,
    /// An instruction's template that is not there, or one with no part or a part that is not a string.
    Template,
    Feedback,
    /// An empty range, a target that is not after it in the code, or two ranges that overlap without the one
    /// listed first being inside the other.
    Handler,
    /// Positions out of the code's order, or after its end.
    Position,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerifyError {
    /// The instruction, or the handler for `Fault::Handler` (the later of two that do not nest), or the position
    /// for `Fault::Position`, or the template when it is the template itself that is wrong. Which function it is in is not said.
    pub at: usize,
    pub fault: Fault,
}

/// Checks `f` and every function in it.
pub fn verify(f: &Function) -> Result<(), VerifyError> {
    // A list and not recursion, because functions nest as deep as the source does. A function that several hold is
    // checked once.
    let mut todo = vec![f];
    let mut seen = HashSet::new();
    while let Some(f) = todo.pop() {
        if seen.insert(f as *const Function) {
            verify_one(f)?;
            todo.extend(f.functions.iter().rev().map(|inner| &**inner));
        }
    }
    Ok(())
}

fn verify_one(f: &Function) -> Result<(), VerifyError> {
    let shape = |ok: bool| if ok { Ok(()) } else { Err(VerifyError { at: 0, fault: Fault::Shape }) };
    shape(usize::from(f.near) <= NEAR && usize::from(f.params) + 2 + usize::from(f.flags.arguments) + usize::from(f.flags.new_target) <= usize::from(f.near))?;
    shape(f.flags.arguments || !f.flags.mapped)?;
    shape(!f.flags.rest || f.params > 0 && !f.flags.mapped)?;
    shape(f.consts.iter().all(|k| !matches!(k, Const::BigInt(limbs) if limbs.last() == Some(&0) || limbs.len() > MAX_BIGINT_LIMBS)))?;
    shape(!f.code.is_empty() && u32::try_from(f.code.len()).is_ok())?;
    for (pc, &op) in f.code.iter().enumerate() {
        check(f, pc, op).map_err(|fault| VerifyError { at: pc, fault })?;
    }
    let string = |k: u16| matches!(f.consts.get(usize::from(k)), Some(Const::Str(_)));
    for (at, t) in f.templates.iter().enumerate() {
        if t.is_empty() || !t.iter().all(|part| string(part.raw) && part.cooked.is_none_or(string)) {
            return Err(VerifyError { at, fault: Fault::Template });
        }
    }
    let last = f.code.len() - 1;
    if !f.code[last].ends_flow() {
        return Err(VerifyError { at: last, fault: Fault::FallsOff });
    }
    for (at, h) in f.handlers.iter().enumerate() {
        // A target before the range could throw its way round a loop that is never charged.
        let ok = h.start < h.end && h.end <= h.target && (h.target as usize) < f.code.len();
        if !ok || u16::from(h.value) >= f.near {
            return Err(VerifyError { at, fault: Fault::Handler });
        }
    }
    if let Err(at) = nested(&f.handlers) {
        return Err(VerifyError { at, fault: Fault::Handler });
    }
    let mut after = 0;
    for (at, p) in f.positions.iter().enumerate() {
        // `Function::position` searches them, so they are sorted, one to an instruction.
        if u64::from(p.pc) < after || p.pc as usize >= f.code.len() {
            return Err(VerifyError { at, fault: Fault::Position });
        }
        after = u64::from(p.pc) + 1;
    }
    Ok(())
}

/// Whether every two ranges are apart or the one listed first is inside the other and not the same range; if not,
/// the later of two that are neither. `Function::handler` takes the first range that holds the instruction: with this, that is
/// the innermost one and no handler is hidden by another.
fn nested(handlers: &[Handler]) -> Result<(), usize> {
    let mut order: Vec<usize> = (0..handlers.len()).collect();
    // By where they start, the longer first: a range comes after every range it is inside.
    order.sort_by_key(|&i| (handlers[i].start, Reverse(handlers[i].end)));
    // The ranges that hold the one being looked at, the outermost first.
    let mut open: Vec<usize> = Vec::new();
    for i in order {
        let h = handlers[i];
        while open.last().is_some_and(|&o| handlers[o].end <= h.start) {
            open.pop();
        }
        if let Some(&o) = open.last() {
            // It starts inside `outer`, so it has to end there and be listed first. Of two that are the same range the
            // sort keeps the first one first, so the second is refused here as listed after its outer range.
            if h.end > handlers[o].end || i > o {
                return Err(i.max(o));
            }
        }
        open.push(i);
    }
    Ok(())
}

fn check(f: &Function, pc: usize, op: Op) -> Result<(), Fault> {
    let mut fault = Ok(());
    let mut need = |ok: bool, what: Fault| {
        if !ok && fault.is_ok() {
            fault = Err(what);
        }
    };
    op.operands(|o| match o {
        Operand::W(r) | Operand::R(r) | Operand::Window(r) => need(u16::from(r) < f.near, Fault::Register),
        Operand::Far(r) => need(r < f.far, Fault::Register),
        Operand::K(k) => need(usize::from(k) < f.consts.len(), Fault::Constant),
        Operand::FarK(k) => need((k as usize) < f.consts.len(), Fault::Constant),
        Operand::Name(k) => need(matches!(f.consts.get(usize::from(k)), Some(Const::Str(_))), Fault::Name),
        Operand::Fun(k) => need(usize::from(k) < f.functions.len(), Fault::Function),
        Operand::Tpl(t) => need(usize::from(t) < f.templates.len(), Fault::Template),
        Operand::Fb(k) => need(k < f.feedback || (k == crate::SHARED_FEEDBACK && f.feedback == crate::SHARED_FEEDBACK), Fault::Feedback),
        Operand::Rel(_) | Operand::To(_) | Operand::Imm(_) | Operand::Argc(_) | Operand::Depth(_) | Operand::Slot(_) => {}
        Operand::Int8(_) | Operand::Int32(_) => {}
    });
    if let Some(target) = op.target(pc) {
        let forward = target > pc as i64;
        let in_code = (0..f.code.len() as i64).contains(&target);
        need(in_code && forward != matches!(op, Op::Loop { .. }), Fault::Jump);
    }
    if let Op::RegExp { flags, .. } = op {
        need((0..=255).contains(&flags), Fault::Shape);
    }
    if let Op::NameFunction { kind, .. } = op {
        need((0..=2).contains(&kind), Fault::Shape);
    }
    if let Op::DefineMember { kind, .. } = op {
        need((0..=3).contains(&kind), Fault::Shape);
    }
    if let Op::IteratorClose { quiet, .. } = op {
        need((0..=1).contains(&quiet), Fault::Shape);
    }
    if let Op::AddDisposable { async_mode, .. } = op {
        need((0..=1).contains(&async_mode), Fault::Shape);
    }
    if let Op::DefinePrivate { kind, .. } = op {
        need((0..=1).contains(&kind), Fault::Shape);
    }
    if let Op::AsyncSettle { reject, .. } = op {
        need((0..=1).contains(&reject), Fault::Shape);
    }
    if let Op::MapArgument { index, .. } = op {
        need(f.flags.mapped && index < f.params, Fault::Shape);
    }
    if let Op::Call { w, argc, .. } | Op::Construct { w, argc, .. } | Op::ConstructAs { w, argc, .. } | Op::DirectEval { w, argc, .. } = op {
        need(usize::from(w) + 2 + usize::from(argc) <= usize::from(f.near), Fault::Register);
    }
    if let Op::DirectEval { site, .. } | Op::DirectEvalList { site, .. } = op {
        need(usize::from(site) < f.eval_sites.len(), Fault::Shape);
    }
    fault
}
