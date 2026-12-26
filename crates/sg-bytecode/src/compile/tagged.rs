//! Tagged templates.
use super::*;
use crate::func::Part;
use boa_ast::expression::TaggedTemplate;

impl Body<'_, '_> {
    /// A call of the tag with the array of the template's strings and then what stands between them. The tag has the
    /// `this` it would have in a call. A tag named `eval` is no direct `eval`.
    pub(super) fn tagged_template(&mut self, t: &TaggedTemplate, d: u8) -> R {
        let (w, this) = (self.temp()?, self.temp()?);
        self.callee(t.tag(), w, this)?;
        let strings = self.temp()?;
        let parts = t.cookeds().iter().zip(t.raws());
        let parts = parts.map(|(cooked, raw)| Ok(Part { cooked: cooked.map(|s| self.name(s)).transpose()?, raw: self.name(*raw)? }));
        let parts = parts.collect::<R<Box<[Part]>>>()?;
        let place = self.asm.template(parts)?;
        self.asm.emit(Op::LoadTemplate { d: strings, t: place });
        let argc = self.arguments(t.exprs())?.checked_add(1).ok_or(CompileError::TooLarge)?;
        let at = t.span().start();
        self.asm.position(at.line_number(), at.column_number());
        let fb = self.asm.feedback()?;
        self.asm.emit(Op::Call { d, w, argc, fb });
        Ok(())
    }
}
