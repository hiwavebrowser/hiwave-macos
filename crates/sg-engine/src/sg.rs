//! The in-tree engine, as far as it goes: numbers, strings, functions, objects and control flow.
use sg_bytecode::{compile, compile_module, CompileError};
use sg_engine_api::{End, Outcome};
use sg_vm::model::Model;
use sg_vm::{intrinsic, Attrs, Halt, Host, ModuleId, NativeFn, Side, Store, Vm, Zone};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

/// Runs on a script thread (`crate::spawn_script_thread`), whose stack the parser counts on. It does not implement [`crate::Engine`] yet, because that cannot say "not built": see [`SgEngine::try_run`].
///
/// What it says of itself without a store is on [`Model`], which is simple and has none of the short ways a store may
/// offer. The browser's store is `sg_store::HeapStore`; [`SgEngine::over`] takes that one too.
pub struct SgEngine<S: Store = Model> {
    vm: Vm<S>,
}

/// The system's clock and no time zone: a program that asks for local time stops. [`SgEngine::set_host`] brings a zone.
struct SystemClock;

impl Host for SystemClock {
    fn now(&self) -> f64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |since| since.as_millis() as f64)
    }

    fn zone(&self, _: i64, _: Side) -> Option<Zone> {
        None
    }
}

/// The registers of the stores made here.
pub const REGISTERS: usize = 1 << 17;

impl Default for SgEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl SgEngine {
    pub fn new() -> Self {
        Self::with_stress(0)
    }

    /// Moves every object before each `stress`th allocation.
    pub fn with_stress(stress: u32) -> Self {
        Self::over(Model::new(REGISTERS, stress))
    }

    /// As [`SgEngine::with_stress`], where no map or set takes more than `most` entries (a power of two).
    pub fn with_table_most(stress: u32, most: u32) -> Self {
        Self::over(Model::new(REGISTERS, stress).with_table_most(most))
    }

    /// Lets the store write plain elements in one step, which it does not do unless it is told to.
    pub fn putting_elements(self) -> Self {
        self.vm.scope().store().put_elements(true);
        self
    }

    /// Has the store lend its rows of elements to the library, which then reads arrays the short way.
    pub fn lending_elements(self) -> Self {
        self.vm.scope().store().lend_elements(true);
        self
    }
}

impl<S: Store> SgEngine<S> {
    /// On `store`, whichever that is.
    pub fn over(store: S) -> Self {
        let mut vm = Vm::new(store).expect("an empty heap has room");
        // The rest is for the frames of whatever is running when the limit is met, and for the collector.
        vm.set_native_stack(crate::SCRIPT_THREAD_STACK_SIZE / 8 * 3);
        vm.set_host(Box::new(SystemClock));
        let installed = sg_builtins::install(&vm).and_then(|()| sg_builtins::install_shadow_realm(&vm));
        assert!(installed.is_ok(), "the library fits an empty heap");
        sg_intl::install(&vm);
        SgEngine { vm }
    }

    /// Its store, for a test to count with or to set.
    pub fn store(&self) -> &S {
        self.vm.scope().store()
    }

    /// Gives a program every name of the global object, which it stops for otherwise: a browser has more of them.
    pub fn with_global_names(self) -> Self {
        self.vm.set_allow_global_names(true);
        self
    }

    /// Words the messages itself that it does not know from V8, as in a browser. Otherwise a program that reads one stops.
    pub fn in_our_words(self) -> Self {
        self.vm.set_allow_unworded_messages(true);
        self
    }

    /// Runs functions as machine code from their first call on, where there is any: on macOS arm64, and not on [`Model`].
    pub fn compiling_at_first_call(self) -> Self {
        self.vm.compile_at_first_call();
        self
    }

    /// How many bytes of machine code it has made.
    pub fn machine_code(&self) -> usize {
        self.vm.jit_memory().0
    }

    /// Takes the clock and the time zone from `host` instead.
    pub fn set_host(&mut self, host: Box<dyn Host>) {
        self.vm.set_host(host);
    }

    /// Gives programs `function` as a global.
    pub fn add_function(&mut self, name: &str, length: u32, function: NativeFn<S>) {
        let cx = self.vm.scope();
        let add = || cx.define(cx.at(intrinsic::GLOBAL), cx.key(name)?, cx.function(name, length, function)?, Attrs::HIDDEN);
        assert!(add().is_ok(), "there is room before a program runs");
    }

    /// As `Engine::run`, or what the program needs that is not built yet.
    pub fn try_run(self, source: &str) -> Result<Outcome, String> {
        let main = match compile(source, crate::SCRIPT_THREAD_STACK_SIZE / 2) {
            Ok(main) => main,
            Err(CompileError::Syntax(_)) => return Ok(Outcome { lines: Vec::new(), end: End::Threw("SyntaxError".to_owned()) }),
            Err(other) => return Err(not_compiled(other)),
        };
        let program = self.vm.load(&main).map_err(|e| format!("bad bytecode: {e:?}"))?;
        let end = match self.vm.run(program) {
            Ok(_) => End::Normal,
            Err(Halt::Throw) => match self.vm.name_of_thrown() {
                Ok(name) => End::Threw(name.unwrap_or_else(|| "Uncaught".to_owned())),
                Err(Halt::Unsupported(what)) => return Err(what.to_owned()),
                Err(_) => return Err("interrupted".to_owned()),
            },
            Err(halt) => return Err(stopped(halt)),
        };
        self.run_jobs()?;
        Ok(Outcome { lines: self.vm.output(), end })
    }

    /// Runs the jobs that wait, also when the program threw. What a job throws is the host's to report, and here is nobody
    /// to report it to.
    fn run_jobs(&self) -> Result<(), String> {
        loop {
            match self.vm.run_jobs() {
                Ok(()) => return Ok(()),
                Err(Halt::Throw) => {
                    let cx = self.vm.scope();
                    let _ = cx.caught();
                }
                Err(halt) => return Err(stopped(halt)),
            }
        }
    }

    /// Runs the module `files[0]`, with a name and a text for each; a specifier is `./` and a name. Returns what was
    /// printed and the end as [`Outcome::render`] writes them, with the error's message too.
    pub fn try_run_modules(&self, files: &[(&str, &str)]) -> Result<String, String> {
        let end = match self.modules(files)? {
            Ok(()) => "# ok\n".to_owned(),
            Err(Halt::Throw) => {
                let cx = self.vm.scope();
                let text = || -> Result<Option<String>, Halt> {
                    let error = cx.caught()?;
                    if !cx.is_object(error) {
                        return Ok(None);
                    }
                    let (name, message) = (cx.get(error, cx.key("name")?)?, cx.get(error, cx.key("message")?)?);
                    Ok(cx.is_string(name).then(|| format!("{}: {}", String::from_utf16_lossy(&cx.units(name)), String::from_utf16_lossy(&cx.units(message)))))
                };
                format!("# throw {}\n", text().map_err(stopped)?.unwrap_or_else(|| "Uncaught".to_owned()))
            }
            Err(halt) => return Err(stopped(halt)),
        };
        self.run_jobs()?;
        Ok(self.vm.output().into_iter().map(|line| line + "\n").collect::<String>() + &end)
    }

    fn modules(&self, files: &[(&str, &str)]) -> Result<Result<(), Halt>, String> {
        let mut made: HashMap<&str, ModuleId> = HashMap::new();
        let mut add = |name: &str| -> Result<(ModuleId, bool), String> {
            let (name, text) = files.iter().find(|(n, _)| *n == name).ok_or("a file that is not there")?;
            if let Some(id) = made.get(name) {
                return Ok((*id, false));
            }
            let code = compile_module(text, crate::SCRIPT_THREAD_STACK_SIZE / 2).map_err(not_compiled)?;
            let id = self.vm.add_module(code, &format!("https://modules.test/{name}")).map_err(|e| format!("bad bytecode: {e:?}"))?;
            made.insert(name, id);
            Ok((id, true))
        };
        let (root, _) = add(files.first().ok_or("no files")?.0)?;
        let mut waiting = vec![root];
        while let Some(module) = waiting.pop() {
            for (n, specifier) in self.vm.module_requests(module).iter().enumerate() {
                let specifier = String::from_utf16_lossy(specifier);
                let (target, new) = add(specifier.strip_prefix("./").ok_or("a specifier without ./")?)?;
                self.vm.set_module(module, n, target);
                waiting.extend(new.then_some(target));
            }
        }
        Ok(self.vm.link(root).and_then(|()| self.vm.evaluate(root)))
    }
}

fn not_compiled(error: CompileError) -> String {
    match error {
        CompileError::Syntax(what) => format!("a syntax error: {what}"),
        // How deep the parser can go is this build's limit, not the language's, so there is no answer to give.
        CompileError::TooDeep => "a program nested this deep".to_owned(),
        CompileError::Unsupported(what) => what.to_owned(),
        CompileError::TooLarge => "a function this large".to_owned(),
    }
}

fn stopped(halt: Halt) -> String {
    match halt {
        Halt::Interrupted => "interrupted".to_owned(),
        Halt::Unsupported(what) => what.to_owned(),
        Halt::Throw => "an exception while the end was read".to_owned(),
    }
}
