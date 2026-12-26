//! What a module's text says about itself and about other modules.
use crate::func::Function;
use std::rc::Rc;

/// A specifier or the name of an import or export, in UTF-16 code units.
pub type Name = Rc<[u16]>;

/// What is asked of another module: one of its exports, or all of them as a namespace object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wanted {
    Export(Name),
    Namespace,
}

/// `request` is an index in [`Module::requests`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    pub request: u32,
    pub wanted: Wanted,
    /// The name it has in this module.
    pub local: Name,
}

/// `export {a as b} from`, `export * as b from`, and `export {b}` of something imported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Indirect {
    pub export: Name,
    pub request: u32,
    pub wanted: Wanted,
}

/// An export of one of the module's own bindings: `slot` in its environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Local {
    pub export: Name,
    pub slot: u16,
    /// Nothing assigns the binding after its declaration, so once it has a value it keeps it.
    pub fixed: bool,
}

/// A compiled module.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Module {
    /// Makes the module's environment, puts the functions that others can reach into it, and returns the module's code
    /// as a function. Its own environment is the one with the imports.
    pub setup: Rc<Function>,
    /// The specifiers of the modules it needs, each once, in the order of the text.
    pub requests: Vec<Name>,
    /// In the order of the text. Each has [`Module::IMPORT_SLOTS`] slots in the environment of the imports; after them come
    /// `import.meta`, the hole until it is first read, and the module's number.
    pub imports: Vec<Import>,
    pub locals: Vec<Local>,
    /// In the order of the text.
    pub indirect: Vec<Indirect>,
    /// The requests of `export * from`.
    pub stars: Vec<u32>,
}

impl Module {
    /// For [`crate::Op::LoadImport`]: the value or the hole, a function that stands for the environment with the variable,
    /// and twice the slot there, plus one if the binding is [`Local::fixed`].
    pub const IMPORT_SLOTS: u16 = 3;
    /// The most imports a module can have, by the number of slots an environment can.
    pub const IMPORTS: u16 = (u16::MAX - 2) / Module::IMPORT_SLOTS;

    /// The slots of the environment `setup` is made in.
    pub fn slots(&self) -> u16 {
        self.imports.len() as u16 * Module::IMPORT_SLOTS + 2
    }
}
