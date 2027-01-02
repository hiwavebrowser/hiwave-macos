//! Standalone Striped Gorilla shell and Chrome fixture runner.
mod sg;

pub use sg::{SgEngine, REGISTERS};
pub use sg_engine_api::{End, Engine, Outcome};

/// Match the browser's script stack when compiling deeply nested inputs.
pub const SCRIPT_THREAD_STACK_SIZE: usize = 16 * 1024 * 1024;

pub fn spawn_script_thread<F, T>(name: &str, f: F) -> std::io::Result<std::thread::JoinHandle<T>>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    std::thread::Builder::new().name(name.into()).stack_size(SCRIPT_THREAD_STACK_SIZE).spawn(f)
}

#[cfg(test)]
mod tests;
