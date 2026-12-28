//! What the library keeps beside the heap, in Rust: one value of a type for the life of the realm. The collector does not
//! look inside, so it holds no value of the program; those go in the realm's registers ([`Scope::keep`]).
use crate::{Halt, Scope, Store};
use std::any::Any;
use std::cell::OnceCell;

#[derive(Default)]
pub(crate) struct Attached([OnceCell<Box<dyn Any>>; 4]);

impl<'v, S: Store> Scope<'v, S> {
    /// Keeps `value`, to be found again by its type. Calling again with an already-attached type is a no-op so
    /// multiple realms in one VM share caches such as compiled regular expressions.
    pub fn attach<T: Any>(&self, value: T) -> Result<(), Halt> {
        if self.attached::<T>().is_some() {
            return Ok(());
        }
        let mut value: Box<dyn Any> = Box::new(value);
        for place in &self.vm().attached.0 {
            match place.set(value) {
                Ok(()) => return Ok(()),
                Err(back) => value = back,
            }
        }
        Err(Halt::Unsupported("another thing attached to a realm"))
    }

    pub fn attached<T: Any>(&self) -> Option<&'v T> {
        self.vm().attached.0.iter().find_map(|place| place.get()?.downcast_ref())
    }
}
