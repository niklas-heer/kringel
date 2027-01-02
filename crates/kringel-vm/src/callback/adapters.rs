//! The adapter decodes only owned values. It cannot lend a register to Rust.

use super::{Callback, CallbackSlot, Context};
use crate::convert::{self, ConvertError};
use crate::error::Raised;
use crate::value::Value;
use crate::{CallbackError, ErrorKind, FromPython, IntoPython, Vm};

/// A positional Rust function with zero to four arguments.
pub trait Infallible<Args> {
    #[doc(hidden)]
    fn wrap(self) -> Callback;
}

/// A Rust callback that accepts a context and can raise a Python exception.
pub trait Fallible<Args> {
    #[doc(hidden)]
    fn wrap(self) -> Callback;
}

fn input<T: FromPython>(vm: &mut Vm, value: Value, index: usize) -> Result<T, Raised> {
    convert::decode(vm, value).map_err(|error| match error {
        ConvertError::Raised(error) => error,
        ConvertError::Host(error) => Raised::new(
            CallbackError::host_kind(&error),
            format!("argument {index}: {error}"),
        ),
    })
}

fn output<T: IntoPython>(vm: &mut Vm, result: T) -> Result<Value, Raised> {
    vm.check_stop()?;
    convert::encode(vm, result).map_err(|error| match error {
        ConvertError::Raised(error) => error,
        ConvertError::Host(error) => Raised::new(
            ErrorKind::TypeError,
            format!("invalid callback result: {error}"),
        ),
    })
}

macro_rules! adapter {
    ($n:literal, $( $ty:ident $index:literal $arg:ident ),*) => {
        impl<F, R, $($ty,)*> Infallible<($($ty,)*)> for F
        where
            F: FnMut($($ty),*) -> R + Send + 'static,
            R: IntoPython,
            $($ty: FromPython,)*
        {
            fn wrap(mut self) -> Callback {
                Callback {
                    arity: $n,
                    slot: CallbackSlot(Some(Box::new(move |vm, args| {
                        let &[$($arg),*] = args else { return Err(Raised::unset()); };
                        $(let $arg = input::<$ty>(vm, $arg, $index)?;)*
                        output(vm, self($($arg),*))
                    }))),
                }
            }
        }

        impl<F, R, $($ty,)*> Fallible<($($ty,)*)> for F
        where
            F: FnMut(&mut Context<'_>, $($ty),*) -> Result<R, CallbackError> + Send + 'static,
            R: IntoPython,
            $($ty: FromPython,)*
        {
            fn wrap(mut self) -> Callback {
                Callback {
                    arity: $n,
                    slot: CallbackSlot(Some(Box::new(move |vm, args| {
                        let &[$($arg),*] = args else { return Err(Raised::unset()); };
                        $(let $arg = input::<$ty>(vm, $arg, $index)?;)*
                        let result = self(&mut Context::new(vm), $($arg),*);
                        vm.check_stop()?;
                        let value = result.map_err(|error| error.raise(vm))?; output(vm, value)
                    }))),
                }
            }
        }
    };
}

adapter!(0,);
adapter!(1, A 0 a);
adapter!(2, A 0 a, B 1 b);
adapter!(3, A 0 a, B 1 b, C 2 c);
adapter!(4, A 0 a, B 1 b, C 2 c, D 3 d);
