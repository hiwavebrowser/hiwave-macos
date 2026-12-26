//! BigInts in the operators and conversions. The interpreter's loop does numbers itself and comes here with everything
//! else: an operand is converted, once, and then both are numbers, both are BigInts, or the program made a mistake.
//!
//! The arithmetic is `sg_bigint`'s. It works on what the store lends, so an error object is made only after the loan.
use crate::convert::to_int32;
use crate::interp::{power, primitive_number, utf16, Failure, Halt, Hint, Relation, Vm};
use crate::scope::Scope;
use crate::store::{ErrorKind, Kind, OutOfMemory, Store, Word};
use sg_bigint::{BigInt, Error, Meter, Ref};
use std::cmp::Ordering;

const _: () = assert!(sg_bytecode::MAX_BIGINT_LIMBS == sg_bigint::MAX_LIMBS);

type R<T> = Result<T, Halt>;

/// The operators that take a BigInt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Operator {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Exp,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Ushr,
    /// These two are not `+ 1n` and `- 1n`: the second operand is the number 1 and means nothing to a BigInt.
    Inc,
    Dec,
    /// One operand.
    Neg,
    BitNot,
}

impl Operator {
    /// The result for two numbers, as the interpreter's loop has it for those it meets itself.
    fn of_numbers<V: Word>(self, x: f64, y: f64) -> V {
        let (i, j) = (to_int32(x), to_int32(y));
        match self {
            Operator::Add | Operator::Inc => V::number(x + y),
            Operator::Sub | Operator::Dec => V::number(x - y),
            Operator::Mul => V::number(x * y),
            Operator::Div => V::number(x / y),
            Operator::Mod => V::number(x % y),
            Operator::Exp => V::number(power(x, y)),
            Operator::BitAnd => V::int32(i & j),
            Operator::BitOr => V::int32(i | j),
            Operator::BitXor => V::int32(i ^ j),
            Operator::Shl => V::int32(i.wrapping_shl(j as u32)),
            Operator::Shr => V::int32(i.wrapping_shr(j as u32)),
            Operator::Ushr => V::number((i as u32).wrapping_shr(j as u32).into()),
            Operator::Neg => V::from_f64(-x),
            Operator::BitNot => V::int32(!i),
        }
    }
}

/// Runs `f` on a BigInt. As in [`Store::with_bigint`], `f` allocates nothing in the store.
fn lend<S: Store, T>(store: &S, bigint: S::V, f: impl FnOnce(Ref) -> T) -> T {
    store.with_bigint(bigint, |negative, limbs| f(Ref::new(negative, limbs).expect("no store is given a longer one")))
}

impl<S: Store> Vm<S> {
    /// `ToNumeric`: a number, or a BigInt as it is. `value` is used at once.
    #[cold]
    #[inline(never)]
    pub(crate) fn numeric(&self, value: S::V) -> R<S::V> {
        let value = if value.is_object() {
            let cx = Scope::open(self);
            self.to_primitive(cx.cell(cx.root(value)?)?, Hint::Number)?
        } else {
            value
        };
        if value.kind() == Kind::BigInt {
            return Ok(value);
        }
        self.number_of(value).map(S::V::number)
    }

    /// `op` for operands that are not both numbers already: each is converted once, the left one first, and only then
    /// does it matter whether they go together. All of it is here and none in the interpreter's loop, which is one
    /// function: what an operator does there takes registers from all the others.
    #[cold]
    #[inline(never)]
    pub(crate) fn arithmetic(&self, op: Operator, a: S::V, b: S::V) -> R<S::V> {
        if let (Some(x), Some(y)) = (primitive_number(&self.store, a), primitive_number(&self.store, b)) {
            return Ok(op.of_numbers(x, y));
        }
        let cx = Scope::open(self);
        let (a, b) = (cx.cell(cx.root(a)?)?, cx.cell(cx.root(b)?)?);
        a.set(self.numeric(a.get())?);
        b.set(self.numeric(b.get())?);
        let (a, b) = (a.get(), b.get());
        match (a.kind(), b.kind()) {
            (Kind::BigInt, Kind::BigInt) => self.compute(op, a, b),
            (Kind::BigInt, _) if matches!(op, Operator::Inc | Operator::Dec) => self.compute(op, a, a),
            (Kind::BigInt, _) | (_, Kind::BigInt) => Err(self.error(ErrorKind::Type, "Cannot mix BigInt and other types, use explicit conversions")),
            _ => Ok(op.of_numbers(self.number_of(a)?, self.number_of(b)?)),
        }
    }

    /// `-a` or `~a`, for what is not a number already.
    #[cold]
    #[inline(never)]
    pub(crate) fn unary(&self, op: Operator, a: S::V) -> R<S::V> {
        let a = self.numeric(a)?;
        if a.kind() == Kind::BigInt {
            return self.compute(op, a, a);
        }
        let x = self.number_of(a)?;
        Ok(op.of_numbers(x, x))
    }

    /// The result of `op` for two BigInts. An operator with one operand gets it twice.
    fn compute(&self, op: Operator, a: S::V, b: S::V) -> R<S::V> {
        let f: fn(Ref, Ref, &mut Meter) -> Result<BigInt, Error> = match op {
            Operator::Add => sg_bigint::add,
            Operator::Sub => sg_bigint::sub,
            Operator::Mul => sg_bigint::mul,
            Operator::Div => sg_bigint::div,
            Operator::Mod => sg_bigint::rem,
            Operator::Exp => sg_bigint::pow,
            Operator::BitAnd => sg_bigint::bit_and,
            Operator::BitOr => sg_bigint::bit_or,
            Operator::BitXor => sg_bigint::bit_xor,
            Operator::Shl => sg_bigint::shl,
            Operator::Shr => sg_bigint::shr,
            Operator::Ushr => return Err(self.error(ErrorKind::Type, "BigInts have no unsigned right shift, use >> instead")),
            Operator::Inc => |x, _, meter| sg_bigint::inc(x, meter),
            Operator::Dec => |x, _, meter| sg_bigint::dec(x, meter),
            Operator::Neg => |x, _, meter| sg_bigint::neg(x, meter),
            Operator::BitNot => |x, _, meter| sg_bigint::bit_not(x, meter),
        };
        self.new_bigint(self.with_bigint(a, |x, meter| lend(&self.store, b, |y| f(x, y, meter))))
    }

    /// Runs `f` on a BigInt with the meter its work is charged to. `f` allocates nothing in the store.
    pub(crate) fn with_bigint<T>(&self, bigint: S::V, f: impl FnOnce(Ref, &mut Meter) -> T) -> T {
        lend(&self.store, bigint, |x| f(x, &mut |units| self.charge(units).is_ok()))
    }

    /// A result as a value, or as the error it is in Chrome.
    pub(crate) fn new_bigint(&self, result: Result<BigInt, Error>) -> R<S::V> {
        let result = result.map_err(|e| self.bigint_error(e))?;
        let result = result.as_ref();
        self.store.new_bigint(result.is_negative(), result.limbs()).map_err(OutOfMemory::halt)
    }

    /// What the program is thrown, or the halt if it was asked to stop.
    pub(crate) fn bigint_error(&self, error: Error) -> Halt {
        let message = match error {
            Error::TooBig => "Maximum BigInt size exceeded",
            Error::DivisionByZero => "Division by zero",
            Error::NegativeExponent => "Exponent must be positive",
            Error::StringTooLong => "Invalid string length",
            Error::BadRadix => "toString() radix argument must be between 2 and 36",
            // Its message has the number in it, which only the caller knows.
            Error::NotAnInteger => return Halt::Unsupported("a number as a bigint"),
            Error::Stopped => return Halt::Interrupted,
        };
        self.error(ErrorKind::Range, message)
    }

    /// `StringToBigInt`: `None` for a text that is no BigInt.
    pub(crate) fn parse_bigint(&self, string: S::V) -> R<Option<BigInt>> {
        self.store.with_string(string, |units| sg_bigint::parse(units, &mut |units| self.charge(units).is_ok())).map_err(|e| self.bigint_error(e))
    }

    /// A BigInt in base 10.
    pub(crate) fn bigint_units(&self, bigint: S::V) -> R<Vec<u16>> {
        match self.with_bigint(bigint, |x, meter| sg_bigint::to_string(x, 10, meter)) {
            Ok(text) => Ok(utf16(&text)),
            Err(e) => Err(self.bigint_error(e)),
        }
    }

    /// Whether two BigInts are equal.
    pub(crate) fn same_bigint(&self, a: S::V, b: S::V) -> R<bool> {
        self.read_both(a, b, |x, y| x == y)
    }

    /// Runs `f`, which reads two BigInts as far as they are alike, and charges for that first.
    fn read_both<T>(&self, a: S::V, b: S::V, f: impl FnOnce(Ref, Ref) -> T) -> R<T> {
        lend(&self.store, a, |x| {
            lend(&self.store, b, |y| {
                self.charge(x.units().min(y.units()))?;
                Ok(f(x, y))
            })
        })
    }

    /// How a BigInt compares with a primitive that is a string, a number or a BigInt, or becomes a number; `None` when
    /// there is no order between them, as with NaN and a text that is no BigInt.
    fn bigint_order(&self, bigint: S::V, other: S::V) -> R<Option<Ordering>> {
        match other.kind() {
            Kind::BigInt => self.read_both(bigint, other, |x, y| Some(x.cmp(&y))),
            Kind::String => {
                let Some(other) = self.parse_bigint(other)? else { return Ok(None) };
                Ok(Some(lend(&self.store, bigint, |x| x.cmp(&other.as_ref()))))
            }
            _ => match primitive_number(&self.store, other) {
                Some(d) => Ok(lend(&self.store, bigint, |x| sg_bigint::cmp_f64(x, d))),
                None => Err(self.error(ErrorKind::Type, "Cannot convert a Symbol value to a number")),
            },
        }
    }

    /// The order of two primitives of which one or both are BigInts, as [`Vm::bigint_order`] gives it.
    #[cold]
    #[inline(never)]
    fn numeric_order(&self, a: S::V, b: S::V) -> R<Option<Ordering>> {
        if a.kind() == Kind::BigInt {
            self.bigint_order(a, b)
        } else {
            Ok(self.bigint_order(b, a)?.map(Ordering::reverse))
        }
    }

    /// `==` between a BigInt and a primitive of another type that is not a symbol.
    pub(crate) fn numeric_equal(&self, a: S::V, b: S::V) -> R<bool> {
        Ok(self.numeric_order(a, b)? == Some(Ordering::Equal))
    }

    /// `<` and the others between two primitives of which one or both are BigInts.
    pub(crate) fn numeric_relation(&self, a: S::V, b: S::V, relation: Relation) -> R<bool> {
        Ok(self.numeric_order(a, b)?.is_some_and(|order| match relation {
            Relation::Less => order.is_lt(),
            Relation::LessEqual => order.is_le(),
            Relation::Greater => order.is_gt(),
            Relation::GreaterEqual => order.is_ge(),
        }))
    }
}
