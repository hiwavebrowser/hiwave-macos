//! `o.a = o.b = o.c = value`, longer than the registers reach: a bundler writes a module's exports so before it sets
//! them, hundreds in one run.
use super::*;

/// Registers left for the value and for what the targets themselves need.
const ROOM: usize = 32;

/// What a target needs until it is written, in far registers.
enum Kept {
    Named(u16, u16),
    Keyed(u16, u16),
    Private(u16, u16),
    Super(u16, u16, u16),
}

/// The property that `a` writes, when it is a plain `=`.
fn property(a: &Assign) -> Option<&PropertyAccess> {
    match (a.op(), a.lhs()) {
        (AssignOp::Assign, AssignTarget::Access(p)) => Some(p),
        _ => None,
    }
}

/// How many registers the target holds while the rest of the run is evaluated.
fn held_by(p: &PropertyAccess) -> usize {
    match p {
        PropertyAccess::Simple(p) if matches!(p.field(), PropertyAccessField::Const(_)) => 1,
        PropertyAccess::Simple(_) | PropertyAccess::Private(_) => 2,
        PropertyAccess::Super(_) => 3,
    }
}

impl Body<'_, '_> {
    /// Compiles `first` when it begins a run of assignments to properties whose targets do not fit in the registers
    /// together. As in a short run, the targets are evaluated from left to right, then the value, and then the
    /// properties are written from right to left. `false`: it fits, and nothing was compiled.
    pub(super) fn assign_run(&mut self, first: &Assign, d: Option<u8>) -> R<bool> {
        let (mut run, mut need) = (Vec::new(), self.top + ROOM);
        let mut next = Some(first);
        while let Some((a, p)) = next.and_then(|a| Some((a, property(a)?))) {
            need += held_by(p);
            run.push((a, p));
            next = if let Expression::Assign(a) = a.rhs() { Some(a) } else { None };
        }
        if need <= NEAR {
            return Ok(false);
        }
        let top = self.top;
        let mut kept = Vec::with_capacity(run.len());
        for (i, (_, p)) in run.iter().enumerate() {
            if let Some((before, _)) = i.checked_sub(1).map(|i| run[i]) {
                self.mark(before.rhs());
            }
            // Nothing evaluated later can change it: it is copied at once.
            let target = self.reference_of(p, false, false)?;
            kept.push(match target {
                Ref::Named(o, name) => Kept::Named(self.keep(o)?, name),
                Ref::Keyed(o, k) => Kept::Keyed(self.keep(o)?, self.keep(k)?),
                Ref::Private(o, k) => Kept::Private(self.keep(o)?, self.keep(k)?),
                Ref::Super(o, k, this) => Kept::Super(self.keep(o)?, self.keep(k)?, self.keep(this)?),
            });
            self.top = top;
        }
        let Some((last, _)) = run.last() else { return Ok(false) };
        let t = self.or_temp(d)?;
        self.expr_to(last.rhs(), t)?;
        for ((a, _), kept) in run.iter().zip(kept).rev() {
            let top = self.top;
            let target = match kept {
                Kept::Named(o, name) => Ref::Named(self.take(o)?, name),
                Kept::Keyed(o, k) => Ref::Keyed(self.take(o)?, self.take(k)?),
                Kept::Private(o, k) => Ref::Private(self.take(o)?, self.take(k)?),
                Kept::Super(o, k, this) => Ref::Super(self.take(o)?, self.take(k)?, self.take(this)?),
            };
            self.mark_before(a.rhs(), "=");
            self.store(target, t)?;
            self.top = top;
        }
        Ok(true)
    }

    /// Copies `a` to a far register of its own.
    fn keep(&mut self, a: u8) -> R<u16> {
        let r = self.far;
        self.far = self.far.checked_add(1).ok_or(CompileError::TooLarge)?;
        self.asm.emit(Op::StoreFar { r, a });
        Ok(r)
    }

    fn take(&mut self, r: u16) -> R<u8> {
        let d = self.temp()?;
        self.asm.emit(Op::LoadFar { d, r });
        Ok(d)
    }
}
