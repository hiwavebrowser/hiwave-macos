//! Setting up a frame for a call: `this`, the arguments object, the rest parameter.

use super::*;

impl<S: Store> Vm<S> {
    /// Readies the window at `from` to be `next`'s frame and returns the frame's end: `this`, then `undefined` in
    /// every register that is not an argument.
    #[inline(always)]
    pub(super) fn prepare(&self, next: &Loaded, this: Option<S::V>, from: usize, argc: usize, construct: bool, frames: usize) -> Result<usize, Halt> {
        let registers = self.store.registers();
        let f = &*next.f;
        let end = from + f.frame_size();
        if frames >= MAX_FRAMES || end.max(from + NEAR) + RESERVE > registers.len() {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        if f.flags.class && !construct {
            return Err(self.error(ErrorKind::Type, "Class constructor cannot be invoked without 'new'"));
        }
        if construct {
            // `new.target` came in the window's `this` register, which is about to hold the new object.
            if f.flags.new_target {
                registers[intrinsic::SCRATCH].set(registers[from + 1].get());
            }
            if f.flags.derived {
                // The object comes from `super(...)`. The code reads a binding of its own, never this register.
                registers[from + 1].set(S::V::hole());
            } else {
                self.receiver(f, from, true)?;
            }
        } else if let Some(this) = this {
            registers[from + 1].set(this);
        } else if f.flags.this && !f.flags.strict && !registers[from + 1].get().is_object() {
            self.receiver(f, from, false)?;
        }
        // Made while every argument is still there: the ones past the parameters are about to go.
        let (arguments, rest) = {
            // Making the second may move the first.
            let cx = Scope::open(self);
            let arguments = if f.flags.arguments { Some(cx.root(self.arguments(f, from, argc)?)?) } else { None };
            let rest = if f.flags.rest { Some(self.rest(from, usize::from(f.params) - 1, argc)?) } else { None };
            (arguments.map(|a| cx.peek(a)), rest)
        };
        let given = argc.min(usize::from(f.params));
        for cell in &registers[from + given + 2..end] {
            cell.set(S::V::undefined());
        }
        if let Some(rest) = rest {
            registers[from + 1 + usize::from(f.params)].set(rest);
        }
        if let Some(arguments) = arguments {
            registers[from + 2 + usize::from(f.params)].set(arguments);
        }
        if construct && f.flags.new_target {
            registers[from + 2 + usize::from(f.params) + usize::from(f.flags.arguments)].set(registers[intrinsic::SCRATCH].get());
            registers[intrinsic::SCRATCH].set(S::V::undefined());
        }
        Ok(end)
    }

    /// The rest parameter of the call in the window at `from`: an array of the arguments from `first` on.
    #[inline(never)]
    pub(super) fn rest(&self, from: usize, first: usize, argc: usize) -> Result<S::V, Halt> {
        let registers = self.store.registers();
        let cx = Scope::open(self);
        let array = cx.array()?;
        let cell = cx.cell(array)?;
        for i in first..argc {
            self.store.define_data(cell, Key::Index((i - first) as u32), Attrs::DATA, &registers[from + 2 + i]).map_err(OutOfMemory::halt)?;
        }
        Ok(cx.peek(array))
    }

    /// The arguments object of the call in the window at `from`. In a function whose object is mapped the
    /// instructions that follow say which elements are parameters ([`Op::MapArgument`]).
    ///
    /// Slot 0 is the environment the parameters are in and slot 1 an object from each shared index to its slot
    /// there; both stay `undefined` when nothing is shared.
    #[inline(never)]
    pub(super) fn arguments(&self, f: &Function, from: usize, argc: usize) -> Result<S::V, Halt> {
        let registers = self.store.registers();
        let cx = Scope::open(self);
        let object = cx.object_with(cx.at(intrinsic::OBJECT_PROTO), Class::Arguments, 2)?;
        let cell = cx.cell(object)?;
        for i in 0..argc {
            self.store.define_data(cell, Key::Index(i as u32), Attrs::DATA, &registers[from + 2 + i]).map_err(OutOfMemory::halt)?;
        }
        cx.define(object, names::LENGTH, cx.int(argc as i32), Attrs::HIDDEN)?;
        if f.flags.mapped {
            self.store.define_data(cell, names::CALLEE, Attrs::HIDDEN, &registers[from]).map_err(OutOfMemory::halt)?;
        } else {
            let thrower = cx.at(intrinsic::THROW_TYPE_ERROR);
            cx.define_accessor(object, names::CALLEE, thrower, thrower, Attrs::NONE)?;
        }
        cx.define(object, Key::ITERATOR, cx.at(intrinsic::ARRAY_VALUES), Attrs::HIDDEN)?;
        Ok(cx.peek(object))
    }

    /// The `this` of a frame that needs one made: a new object for a constructor, and for sloppy code the global
    /// object or a primitive's wrapper.
    #[inline(never)]
    pub(super) fn receiver(&self, f: &Function, from: usize, construct: bool) -> Result<(), Halt> {
        let registers = self.store.registers();
        let this = &registers[from + 1];
        if construct {
            if f.flags.arrow || f.flags.method {
                return Err(self.error(ErrorKind::Type, "not a constructor"));
            }
            // The register holds `new.target` until now: the new object's prototype is that function's `prototype`,
            // which for a function is its own data property.
            let own = self.store.own(this.get(), names::PROTOTYPE);
            if own.as_ref().is_some_and(|p| p.attrs.accessor()) {
                return Err(Halt::Unsupported("a getter for prototype"));
            }
            let proto = own.map(|p| p.value).filter(|p| p.is_object());
            this.set(proto.unwrap_or_else(|| registers[intrinsic::OBJECT_PROTO].get()));
            this.set(self.store.new_object(this, Class::Ordinary, 0).map_err(OutOfMemory::halt)?);
        } else if this.get().is_nullish() {
            this.set(registers[intrinsic::GLOBAL].get());
        } else {
            this.set(self.to_object(this)?);
        }
        Ok(())
    }
}
