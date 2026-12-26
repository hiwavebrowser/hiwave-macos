//! The in-tree engine, as far as it goes: numbers, strings, functions, objects and control flow.
use sg_bytecode::{compile, CompileError};
use sg_engine_api::{End, Outcome};
use sg_vm::model::Model;
use sg_vm::{intrinsic, Attrs, Halt, Host, NativeFn, Side, Vm, Zone};
use std::time::{SystemTime, UNIX_EPOCH};

/// Runs on a script thread (`rustkit_js::spawn_script_thread`), whose stack the parser counts on. It does not implement [`crate::Engine`] yet, because that cannot say "not built": see [`SgEngine::try_run`].
pub struct SgEngine {
    vm: Vm<Model>,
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

const REGISTERS: usize = 1 << 17;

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
        Self::on(Model::new(REGISTERS, stress))
    }

    /// As [`SgEngine::with_stress`], where no map or set takes more than `most` entries (a power of two).
    pub fn with_table_most(stress: u32, most: u32) -> Self {
        Self::on(Model::new(REGISTERS, stress).with_table_most(most))
    }

    /// Lets the store write plain elements in one step, which it does not do unless it is told to.
    pub fn putting_elements(self) -> Self {
        self.vm.scope().store().put_elements(true);
        self
    }

    fn on(store: Model) -> Self {
        let mut vm = Vm::new(store).expect("an empty heap has room");
        // The rest is for the frames of whatever is running when the limit is met, and for the collector.
        vm.set_native_stack(rustkit_js::SCRIPT_THREAD_STACK_SIZE / 8 * 3);
        vm.set_host(Box::new(SystemClock));
        assert!(sg_builtins::install(&vm).is_ok(), "the library fits an empty heap");
        sg_intl::install(&vm);
        SgEngine { vm }
    }

    /// Has the store lend its rows of elements to the library, which then reads arrays the short way.
    pub fn lending_elements(self) -> Self {
        self.vm.scope().store().lend_elements(true);
        self
    }

    /// Takes the clock and the time zone from `host` instead.
    pub fn set_host(&mut self, host: Box<dyn Host>) {
        self.vm.set_host(host);
    }

    /// Gives programs `function` as a global.
    pub fn add_function(&mut self, name: &str, length: u32, function: NativeFn<Model>) {
        let cx = self.vm.scope();
        let add = || cx.define(cx.at(intrinsic::GLOBAL), cx.key(name)?, cx.function(name, length, function)?, Attrs::HIDDEN);
        assert!(add().is_ok(), "there is room before a program runs");
    }

    /// As `Engine::run`, or what the program needs that is not built yet.
    pub fn try_run(self, source: &str) -> Result<Outcome, String> {
        let main = match compile(source, rustkit_js::SCRIPT_THREAD_STACK_SIZE / 2) {
            Ok(main) => main,
            Err(CompileError::Syntax(_)) => return Ok(Outcome { lines: Vec::new(), end: End::Threw("SyntaxError".to_owned()) }),
            // How deep the parser can go is this build's limit, not the language's, so there is no answer to give.
            Err(CompileError::TooDeep) => return Err("a program nested this deep".to_owned()),
            Err(CompileError::Unsupported(what)) => return Err(what.to_owned()),
            Err(CompileError::TooLarge) => return Err("a function this large".to_owned()),
        };
        let program = self.vm.load(&main).map_err(|e| format!("bad bytecode: {e:?}"))?;
        let end = match self.vm.run(program) {
            Ok(_) => End::Normal,
            Err(Halt::Throw) => match self.vm.name_of_thrown() {
                Ok(name) => End::Threw(name.unwrap_or_else(|| "Uncaught".to_owned())),
                Err(Halt::Unsupported(what)) => return Err(what.to_owned()),
                Err(_) => return Err("interrupted".to_owned()),
            },
            Err(Halt::Interrupted) => return Err("interrupted".to_owned()),
            Err(Halt::Unsupported(what)) => return Err(what.to_owned()),
        };
        // The jobs run also when the program threw. What a job throws is the host's to report, and here is nobody to
        // report it to.
        loop {
            match self.vm.run_jobs() {
                Ok(()) => break,
                Err(Halt::Throw) => {
                    let cx = self.vm.scope();
                    let _ = cx.caught();
                }
                Err(Halt::Interrupted) => return Err("interrupted".to_owned()),
                Err(Halt::Unsupported(what)) => return Err(what.to_owned()),
            }
        }
        Ok(Outcome { lines: self.vm.output(), end })
    }
}
