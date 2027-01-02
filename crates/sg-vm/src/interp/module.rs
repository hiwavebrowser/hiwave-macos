//! Modules. The host finds them, gives them here and says which one each request is; it calls [`Vm::link`] when it has
//! all a module needs, and then [`Vm::evaluate`].
mod graph;
mod namespace;

use super::*;
pub use graph::ModuleId;
use graph::{Binding, Fault, Graph, Step};
use sg_bytecode::{Module, Name, Wanted};

/// How the evaluation of a module ended that did not finish.
#[derive(Clone, Copy)]
enum Ended {
    /// With an exception, which is kept with this module.
    Threw(ModuleId),
    /// `by_host`: as [`Vm::set_module_stop`]'s function said then.
    Stopped { halt: Halt, by_host: bool },
}

/// A module's code in this VM, for as many modules as the host makes of it. It has nothing of any of them: what they
/// import, bind and throw is in the environments [`Vm::link`] makes for each.
#[derive(Clone)]
pub struct LoadedModule {
    code: Rc<Module>,
    /// The number of its `setup`.
    setup: u32,
    url: Rc<str>,
}

impl LoadedModule {
    /// What it was compiled from.
    pub fn text(&self) -> &str {
        &self.code.text
    }

    /// Whether nothing but this code holds its text: a module's functions hold it, one without any has none that do.
    pub fn alone_holds_text(&self) -> bool {
        Rc::strong_count(&self.code.text) == 1
    }
}

struct Made {
    /// The number of its `setup`.
    setup: u32,
    url: Rc<str>,
    /// The realm that keeps its values: the others have nothing of it.
    realm: u32,
}

pub(super) struct Modules {
    graph: Graph<Ended>,
    made: Vec<Made>,
    /// An evaluation is under way.
    running: bool,
}

impl Modules {
    pub(super) fn new() -> Self {
        Modules { graph: Graph::new(), made: Vec::new(), running: false }
    }
}

/// What [`intrinsic::MODULES`] keeps of each module: its `setup`, which stands for the environment of its imports, its
/// code, which stands for that of its own bindings, the exception its evaluation ended with, and its namespace object.
#[derive(Clone, Copy)]
enum Kept {
    Setup,
    Code,
    Error,
    Namespace,
}

impl Kept {
    const ALL: [Kept; 4] = [Kept::Setup, Kept::Code, Kept::Error, Kept::Namespace];

    fn of(self, module: ModuleId) -> Key {
        Key::Index(module.0 * Kept::ALL.len() as u32 + self as u32)
    }
}

impl<S: Store> Vm<S> {
    /// A new module, which nothing has linked. Two with the same code and `url` are two modules. `Err(None)` is out of
    /// memory.
    pub fn add_module(&self, code: Rc<Module>, url: &str) -> Result<ModuleId, Option<VerifyError>> {
        let loaded = self.load_module(code, url)?;
        self.add_loaded_module(&loaded).ok_or(None)
    }

    /// Loads the code of modules that are served from `url`, which their errors and `import.meta` name.
    pub fn load_module(&self, code: Rc<Module>, url: &str) -> Result<LoadedModule, Option<VerifyError>> {
        let url: Rc<str> = url.into();
        let setup = self.load_with_origin(&code.setup, ScriptOrigin { name: url.clone(), withheld: Some(false) })?;
        Ok(LoadedModule { code, setup, url })
    }

    /// [`Vm::add_module`] with code that this VM has loaded. `None` is out of memory.
    pub fn add_loaded_module(&self, loaded: &LoadedModule) -> Option<ModuleId> {
        let id = self.modules.borrow_mut().graph.add(loaded.code.clone()).filter(|id| id.0 < u32::MAX / 8)?;
        self.modules.borrow_mut().made.push(Made { setup: loaded.setup, url: loaded.url.clone(), realm: self.store.active_realm() });
        let cx = Scope::open(self);
        let room = || {
            if !cx.is_object(cx.at(intrinsic::MODULES)) {
                self.store.registers()[intrinsic::MODULES].set(cx.peek(cx.array()?));
            }
            Kept::ALL.iter().try_for_each(|kept| cx.define(cx.at(intrinsic::MODULES), kept.of(id), cx.undefined(), Attrs::DATA))
        };
        room().ok()?;
        Some(id)
    }

    /// The specifiers of the modules it needs. Request `n` is the `n`th of them.
    pub fn module_requests(&self, module: ModuleId) -> Vec<Name> {
        self.modules.borrow().graph.code(module).requests.clone()
    }

    /// Sorted `(key, value)` import attributes for each request in [`Self::module_requests`].
    pub fn module_request_attributes(&self, module: ModuleId) -> Vec<Vec<(Name, Name)>> {
        self.modules.borrow().graph.code(module).request_attributes.clone()
    }

    /// Says which module request `n` of `module` is. Not after it has been linked.
    pub fn set_module(&self, module: ModuleId, n: usize, target: ModuleId) {
        self.modules.borrow_mut().graph.set_target(module, n, target);
    }

    /// Enters the realm of `module`, where what is kept of it is. A dropped realm cannot be entered.
    fn enter_realm_of(&self, module: ModuleId) -> Result<RealmGuard<'_, S>, Halt> {
        let realm = self.modules.borrow().made[module.0 as usize].realm;
        let guard = RealmGuard::enter(&self.store, realm);
        if self.store.active_realm() == realm { Ok(guard) } else { Err(Halt::Unsupported("a module that was not kept")) }
    }

    /// The active realm may be another: the host asks from its own.
    fn kept(&self, module: ModuleId, kept: Kept) -> Result<S::V, Halt> {
        let _realm_guard = self.enter_realm_of(module)?;
        let all = self.store.registers()[intrinsic::MODULES].get();
        self.store.own(all, kept.of(module)).map(|own| own.value).ok_or(Halt::Unsupported("a module that was not kept"))
    }

    /// Connects the imports of `root` and of all it needs. What cannot be connected is a `SyntaxError`, and then none of
    /// these modules is linked. No code of theirs has run.
    pub fn link(&self, root: ModuleId) -> Result<(), Halt> {
        let linked = self.modules.borrow_mut().graph.link(root);
        let linked = match linked {
            Ok(linked) => linked,
            Err(Fault::NotGiven(_)) => return Err(Halt::Unsupported("a module the host has not given")),
            Err(fault) => {
                let text = fault.message().and_then(|text| String::from_utf16(&text).ok());
                return Err(text.map_or(Halt::Unsupported("a message with half a character"), |text| self.error(ErrorKind::Syntax, &text)));
            }
        };
        let _stack_guard = self.enter_stack();
        let cx = Scope::open(self);
        for l in &linked {
            self.make(&cx.child(), l.module)?;
        }
        // Every environment is there now, so in a cycle too each import finds the one it is in.
        for l in &linked {
            let imports = self.kept(l.module, Kept::Setup)?;
            let code = self.modules.borrow().graph.code(l.module).clone();
            for (i, (import, binding)) in code.imports.iter().zip(&l.imports).enumerate() {
                let at = i as u16 * Module::IMPORT_SLOTS;
                let place = match *binding {
                    Binding::Slot { module, slot, fixed } => {
                        self.store.env_set(imports, 0, at + 1, self.kept(module, Kept::Code)?);
                        i32::from(slot) * 4 + i32::from(matches!(import.wanted, Wanted::Member(_))) * 2 + i32::from(fixed)
                    }
                    // The object is made when the import is first read.
                    Binding::Namespace(module) => -1 - module.0 as i32,
                    Binding::Missing => {
                        self.store.env_set(imports, 0, at, S::V::undefined());
                        continue;
                    }
                };
                self.store.env_set(imports, 0, at + 2, S::V::int32(place));
            }
        }
        self.modules.borrow_mut().graph.linked(&linked);
        Ok(())
    }

    /// Makes a module's two environments and its code.
    fn make(&self, cx: &Scope<'_, S>, module: ModuleId) -> Result<(), Halt> {
        let (number, slots) = {
            let modules = self.modules.borrow();
            (modules.made[module.0 as usize].setup, modules.graph.code(module).slots())
        };
        let nothing = cx.root(S::V::undefined())?;
        let env = cx.root(self.store.new_env(cx.cell(nothing)?, slots).map_err(Failure::halt)?)?;
        self.store.env_set(cx.peek(env), 0, slots - 1, S::V::int32(module.0 as i32));
        let proto = &self.store.registers()[intrinsic::FUNCTION_PROTO];
        let setup = cx.root(self.store.new_function(number, cx.cell(env)?, None, proto).map_err(Failure::halt)?)?;
        let code = cx.call(setup, nothing, &[])?;
        for (kept, value) in [(Kept::Setup, setup), (Kept::Code, code)] {
            cx.define(cx.at(intrinsic::MODULES), kept.of(module), value, Attrs::DATA)?;
        }
        Ok(())
    }

    /// Runs what has not run yet of `root` and of all it needs, dependencies first, and the jobs a top-level `await`
    /// waits for. A module that failed fails again the same way without running: with the same exception, or stopped as
    /// it was.
    pub fn evaluate(&self, root: ModuleId) -> Result<(), Halt> {
        self.start_evaluation(root)?;
        if self.modules.borrow().graph.is_evaluating_async(root) {
            self.run_jobs()?;
        }
        self.module_outcome(root).unwrap_or(Ok(()))
    }

    /// How the evaluation of `module` ended: with the exception pending when it threw. `None` while a top-level `await`
    /// waits, and before it was evaluated.
    pub fn module_outcome(&self, module: ModuleId) -> Option<Result<(), Halt>> {
        let result = self.modules.borrow().graph.state_result(module)?;
        Some(self.finish_eval(result))
    }

    /// Whether the host interrupted `module`, or a module it needs. `None` when neither the host nor a limit did.
    pub fn module_stopped_by_host(&self, module: ModuleId) -> Option<bool> {
        match self.modules.borrow().graph.state_result(module)? {
            Err(Ended::Stopped { halt: Halt::Interrupted, by_host }) => Some(by_host),
            _ => None,
        }
    }

    fn ended_with(&self, halt: Halt) -> Ended {
        let by_host = halt == Halt::Interrupted && self.module_stop.get().is_some_and(|by_host| by_host(self));
        Ended::Stopped { halt, by_host }
    }

    /// Whether a module's code is running now, so that [`Vm::start_evaluation`] would be refused.
    pub fn is_evaluating(&self) -> bool {
        self.modules.borrow().running
    }

    /// [`Vm::evaluate`] up to the first `await`: runs no job. [`Vm::module_outcome`] says how it ends.
    pub fn start_evaluation(&self, root: ModuleId) -> Result<(), Halt> {
        let mut walk = {
            let mut modules = self.modules.borrow_mut();
            if modules.running {
                return Err(Halt::Unsupported("evaluating a module while another is evaluated"));
            }
            if !modules.graph.is_linked(root) {
                return Err(Halt::Unsupported("evaluating a module that is not linked"));
            }
            modules.running = true;
            modules.graph.walk(root)
        };
        let _stack_guard = self.enter_stack();
        let end = loop {
            // Nothing is borrowed while a module's code runs.
            let step = self.modules.borrow_mut().graph.next(&mut walk);
            match step {
                Step::Run(module) => {
                    let end = self.run_module(module);
                    self.modules.borrow_mut().graph.ran(&mut walk, end);
                }
                Step::RunAsync(module) => {
                    let end = self.start_async_module(module);
                    self.modules.borrow_mut().graph.ran_async(&mut walk, end);
                }
                Step::End(end) => break end,
            }
        };
        self.modules.borrow_mut().running = false;
        self.finish_eval(end)
    }

    fn finish_eval(&self, end: Result<(), Ended>) -> Result<(), Halt> {
        end.map_err(|ended| match ended {
            Ended::Stopped { halt, .. } => halt,
            Ended::Threw(module) => match self.kept(module, Kept::Error) {
                Ok(error) => {
                    self.store.set_pending(error);
                    Halt::Throw
                }
                Err(halt) => halt,
            },
        })
    }

    fn run_module(&self, module: ModuleId) -> Result<(), Ended> {
        let cx = Scope::open(self);
        let code = self.kept(module, Kept::Code).and_then(|code| cx.root(code)).map_err(|halt| self.ended_with(halt))?;
        match cx.call(code, cx.undefined(), &[]) {
            Ok(_) => Ok(()),
            Err(Halt::Throw) => {
                let kept = cx.caught().and_then(|error| cx.define(cx.at(intrinsic::MODULES), Kept::Error.of(module), error, Attrs::DATA));
                Err(kept.map_or_else(|halt| self.ended_with(halt), |()| Ended::Threw(module)))
            }
            Err(halt) => Err(self.ended_with(halt)),
        }
    }

    /// Starts a top-level-`await` module and attaches a waiter notified via [`Vm::on_module_settled`].
    fn start_async_module(&self, module: ModuleId) -> Result<(), Ended> {
        let cx = Scope::open(self);
        let code = self.kept(module, Kept::Code).and_then(|code| cx.root(code)).map_err(|halt| self.ended_with(halt))?;
        let promise = match cx.call(code, cx.undefined(), &[]) {
            Ok(p) => p,
            Err(Halt::Throw) => {
                let kept = cx.caught().and_then(|error| cx.define(cx.at(intrinsic::MODULES), Kept::Error.of(module), error, Attrs::DATA));
                return Err(kept.map_or_else(|halt| self.ended_with(halt), |()| Ended::Threw(module)));
            }
            Err(halt) => return Err(self.ended_with(halt)),
        };
        let attach = || -> Result<(), Halt> {
            let waiter = cx.object_with(cx.null(), Class::Ordinary, 5)?;
            cx.set_slot(waiter, crate::generator::STATE, cx.int(crate::generator::MODULE_WAIT));
            cx.set_slot(waiter, crate::generator::VALUE, cx.int(module.0 as i32));
            (self.promises.get().wait)(&cx, promise, waiter)
        };
        attach().map_err(|halt| self.ended_with(halt))
    }

    /// Called from the promise job queue when a top-level-`await` module's Promise settles, in whichever realm the queue
    /// runs. The rest of the module's graph goes on in its own. If that was dropped, so was the module.
    pub(crate) fn on_module_settled(&self, id: u32, value: S::V, throws: bool) -> Result<(), Halt> {
        let module = ModuleId(id);
        let Ok(_realm_guard) = self.enter_realm_of(module) else { return Ok(()) };
        if throws {
            let cx = Scope::open(self);
            let err = cx.root(value)?;
            cx.define(cx.at(intrinsic::MODULES), Kept::Error.of(module), err, Attrs::DATA)?;
            self.modules.borrow_mut().graph.async_rejected(module, Ended::Threw(module));
            return Ok(());
        }
        let mut ready = std::collections::BTreeMap::new();
        self.modules.borrow_mut().graph.async_fulfilled(module, &mut ready);
        while let Some((_, parent)) = ready.pop_first() {
            let has_tla = self.modules.borrow().graph.code(parent).has_tla;
            if has_tla {
                self.modules.borrow_mut().graph.async_mark_started(parent);
                if let Err(ended) = self.start_async_module(parent) {
                    self.modules.borrow_mut().graph.async_rejected(parent, ended);
                }
            } else {
                match self.run_module(parent) {
                    Ok(()) => self.modules.borrow_mut().graph.async_fulfilled(parent, &mut ready),
                    Err(ended) => self.modules.borrow_mut().graph.async_rejected(parent, ended),
                }
            }
        }
        Ok(())
    }

    /// An import whose own slot is still the hole, read where the exporting module has it: see [`Module::IMPORT_SLOTS`].
    /// The place is negative for a namespace object, and otherwise four times the slot there, plus two for a member of a
    /// namespace and one for a variable that keeps its value.
    pub(super) fn read_import(&self, env: &Cell<S::V>, depth: u8, slot: u16, at: &Loaded, name: u16) -> Result<S::V, Halt> {
        let place = self.store.env_get(env.get(), depth, slot + 2).as_int32().ok_or(Halt::Unsupported("an import that is not linked"))?;
        if place < 0 {
            let object = self.namespace(ModuleId((-1 - place) as u32))?;
            self.store.env_set(env.get(), depth, slot, object);
            return Ok(object);
        }
        let value = self.store.env_get(self.store.env_get(env.get(), depth, slot + 1), 0, (place >> 2) as u16);
        if value.kind() == Kind::Hole {
            return Err(if place & 2 == 0 { self.not_initialised(at, name) } else { self.unset_member(&Self::name_at(at, name)) });
        }
        // Nothing assigns this binding after its declaration, which has run: it keeps the value.
        if place & 1 == 1 {
            self.store.env_set(env.get(), depth, slot, value);
        }
        Ok(value)
    }

    /// `import.meta`, whose slot is `slot` of the environment `depth` outwards from `env`: made when it is first read, and
    /// the same object ever after.
    #[cold]
    pub(super) fn import_meta(&self, env: &Cell<S::V>, depth: u8, slot: u16) -> Result<S::V, Halt> {
        let made = self.store.env_get(env.get(), depth, slot);
        if made.kind() != Kind::Hole {
            return Ok(made);
        }
        let number = self.store.env_get(env.get(), depth, slot + 1).as_int32();
        let url = number.and_then(|n| self.modules.borrow().made.get(n as usize).map(|made| made.url.clone()));
        let Some(url) = url else { return Err(Halt::Unsupported("import.meta outside a module")) };
        let cx = Scope::open(self);
        let meta = cx.object_with(cx.null(), Class::Ordinary, 0)?;
        // The host's function is not there yet: a program that reads it stops.
        cx.define_accessor(meta, cx.key("resolve")?, cx.at(intrinsic::NOT_BUILT), cx.undefined(), Attrs::ENUMERABLE.with(Attrs::CONFIGURABLE))?;
        cx.define(meta, cx.key("url")?, cx.string(&url)?, Attrs::DATA)?;
        self.store.env_set(env.get(), depth, slot, cx.peek(meta));
        Ok(cx.peek(meta))
    }

    /// Dynamic `import(specifier, options?)`: delegates to the host handler installed via
    /// [`Vm::set_dynamic_import_with`] or [`Vm::set_dynamic_import`].
    #[cold]
    pub(super) fn import_call_with(
        &self,
        specifier: S::V,
        options: Option<S::V>,
        origin: super::ScriptOrigin,
    ) -> Result<S::V, Halt> {
        if let Some(handler) = self.dynamic_import_with.get() {
            let _origin = self.origin.enter_origin(origin);
            let cx = Scope::open(self);
            let spec = cx.root(specifier)?;
            let opts = match options {
                Some(v) => Some(cx.root(v)?),
                None => None,
            };
            let promise = handler(&cx, spec, opts)?;
            return Ok(cx.peek(promise));
        }
        let Some(handler) = self.dynamic_import.get() else {
            return Err(Halt::Unsupported("dynamic import"));
        };
        let _origin = self.origin.enter_origin(origin);
        let cx = Scope::open(self);
        let spec = cx.root(specifier)?;
        let promise = handler(&cx, spec)?;
        Ok(cx.peek(promise))
    }
}
