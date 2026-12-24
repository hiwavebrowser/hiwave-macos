//! What the interpreter and the later tiers may assume about code, checked once before it runs.
use crate::func::{Const, Function};
use crate::op::{Op, Operand};
use crate::NEAR;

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
    Feedback,
    /// An empty range, or a target that is not after it in the code.
    Handler,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerifyError {
    /// The instruction, or the handler for `Fault::Handler`.
    pub at: usize,
    pub fault: Fault,
}

/// Checks `f` and every function in it.
pub fn verify(f: &Function) -> Result<(), VerifyError> {
    let shape = |ok: bool| if ok { Ok(()) } else { Err(VerifyError { at: 0, fault: Fault::Shape }) };
    shape(usize::from(f.near) <= NEAR && usize::from(f.params) + 2 + usize::from(f.flags.arguments) + usize::from(f.flags.new_target) <= usize::from(f.near))?;
    shape(f.flags.arguments || !f.flags.mapped)?;
    shape(!f.code.is_empty() && u32::try_from(f.code.len()).is_ok())?;
    for (pc, &op) in f.code.iter().enumerate() {
        check(f, pc, op).map_err(|fault| VerifyError { at: pc, fault })?;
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
    f.functions.iter().try_for_each(|f| verify(f))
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
        Operand::Name(k) => need(matches!(f.consts.get(usize::from(k)), Some(Const::Str(_))), Fault::Name),
        Operand::Fun(k) => need(usize::from(k) < f.functions.len(), Fault::Function),
        Operand::Fb(k) => need(k < f.feedback, Fault::Feedback),
        Operand::Rel(_) | Operand::To(_) | Operand::Imm(_) | Operand::Argc(_) | Operand::Depth(_) | Operand::Slot(_) => {}
        Operand::Int8(_) | Operand::Int32(_) => {}
    });
    if let Some(target) = op.target(pc) {
        let forward = target > pc as i64;
        let in_code = (0..f.code.len() as i64).contains(&target);
        need(in_code && forward != matches!(op, Op::Loop { .. }), Fault::Jump);
    }
    if let Op::NameFunction { kind, .. } = op {
        need((0..=2).contains(&kind), Fault::Shape);
    }
    if let Op::DefineMember { kind, .. } = op {
        need((0..=3).contains(&kind), Fault::Shape);
    }
    if let Op::DefinePrivate { kind, .. } = op {
        need((0..=1).contains(&kind), Fault::Shape);
    }
    if let Op::MapArgument { index, .. } = op {
        need(f.flags.mapped && index < f.params, Fault::Shape);
    }
    if let Op::Call { w, argc, .. } | Op::Construct { w, argc, .. } | Op::ConstructAs { w, argc, .. } = op {
        need(usize::from(w) + 2 + usize::from(argc) <= usize::from(f.near), Fault::Register);
    }
    fault
}
