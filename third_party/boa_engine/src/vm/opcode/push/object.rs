use crate::{
    Context, JsValue,
    builtins::OrdinaryObject,
    property::Attribute,
    vm::opcode::{IndexOperand, Operation, RegisterOperand},
};

/// `StoreEmptyObject` implements the Opcode Operation for `Opcode::StoreEmptyObject`
///
/// Operation:
///  - Store empty object `{}` in dst.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StoreEmptyObject;

impl StoreEmptyObject {
    #[inline(always)]
    pub(crate) fn operation(dst: RegisterOperand, context: &mut Context) {
        let o = context
            .intrinsics()
            .templates()
            .ordinary_object()
            .create(OrdinaryObject, Vec::default());
        context.vm.set_register(dst.into(), o.into());
    }
}

impl Operation for StoreEmptyObject {
    const NAME: &'static str = "StoreEmptyObject";
    const INSTRUCTION: &'static str = "INST - StoreEmptyObject";
    const COST: u8 = 1;
}

/// HIWAVE PATCH (obj-literal): `StoreObjectLiteral` implements the Opcode
/// Operation for `Opcode::StoreObjectLiteral`
///
/// Operation:
///  - Store a new object made from the template of a literal site in dst.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StoreObjectLiteral;

impl StoreObjectLiteral {
    #[inline(always)]
    pub(crate) fn operation((dst, site): (RegisterOperand, IndexOperand), context: &mut Context) {
        let base = context.intrinsics().templates().ordinary_object();
        let base_addr = base.shape().to_addr_usize();
        let site = &context.vm.frame().code_block().literal_sites[usize::from(site)];
        if site.base.get() != base_addr {
            let mut template = base.clone();
            for key in &site.keys {
                template.property(key.clone(), Attribute::all());
            }
            *site.template.borrow_mut() = Some(template);
            site.base.set(base_addr);
        }
        let o = site
            .template
            .borrow()
            .as_ref()
            .expect("built above")
            .create(OrdinaryObject, vec![JsValue::undefined(); site.keys.len()]);
        context.vm.set_register(dst.into(), o.into());
    }
}

impl Operation for StoreObjectLiteral {
    const NAME: &'static str = "StoreObjectLiteral";
    const INSTRUCTION: &'static str = "INST - StoreObjectLiteral";
    const COST: u8 = 1;
}

/// HIWAVE PATCH (obj-literal): `StoreLiteralSlot` implements the Opcode
/// Operation for `Opcode::StoreLiteralSlot`
///
/// Operation:
///  - Store value in a storage slot of the object `StoreObjectLiteral` made.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StoreLiteralSlot;

impl StoreLiteralSlot {
    #[inline(always)]
    pub(crate) fn operation(
        (object, value, slot): (RegisterOperand, RegisterOperand, IndexOperand),
        context: &mut Context,
    ) {
        let value = context.vm.get_register(value.into()).clone();
        let object = context
            .vm
            .get_register(object.into())
            .as_object()
            .expect("StoreObjectLiteral made an object");
        object.borrow_mut().properties_mut().storage[usize::from(slot)] = value;
    }
}

impl Operation for StoreLiteralSlot {
    const NAME: &'static str = "StoreLiteralSlot";
    const INSTRUCTION: &'static str = "INST - StoreLiteralSlot";
    const COST: u8 = 1;
}
