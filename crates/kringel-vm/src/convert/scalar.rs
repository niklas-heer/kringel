use super::sealed::{Decode, Encode};
use super::{Bytes, ConvertError, Converted, EmptyTuple, Handle, Value, Vm};
use crate::heap;
use crate::types::{bytes, int::IntRef};

macro_rules! integers {
    ($($ty:ty),+) => {$(
        impl Encode for $ty {
            fn encode(self, vm: &mut Vm) -> Converted<Value> {
                Ok(vm.try_int(self)?)
            }
        }

        impl Decode for $ty {
            fn decode(vm: &mut Vm, value: Value) -> Converted<Self> {
                let number = match value {
                    Value::TRUE | Value::FALSE => None,
                    _ => vm.as_int(value),
                };
                match number {
                    Some(IntRef::Small(n)) => Self::try_from(n).ok(),
                    Some(IntRef::Big(n)) => Self::try_from(n).ok(),
                    None => return Err(ConvertError::mismatch(vm, value, "int")),
                }.ok_or_else(|| ConvertError::overflow(stringify!($ty)))
            }
        }
    )+};
}

integers!(
    i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize
);

impl Encode for f64 {
    fn encode(self, _: &mut Vm) -> Converted<Value> {
        Ok(Value::float(self))
    }
}

impl Encode for f32 {
    fn encode(self, _: &mut Vm) -> Converted<Value> {
        Ok(Value::float(self.into()))
    }
}

impl Decode for f64 {
    fn decode(vm: &mut Vm, value: Value) -> Converted<Self> {
        vm.as_float(value)
            .ok_or_else(|| ConvertError::mismatch(vm, value, "float"))
    }
}

impl Decode for f32 {
    #[allow(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "Rust rounds to f32 after the range check"
    )]
    fn decode(vm: &mut Vm, value: Value) -> Converted<Self> {
        let number = f64::decode(vm, value)?;
        if number.is_finite() && number.abs() > f64::from(Self::MAX) {
            return Err(ConvertError::overflow("f32"));
        }
        Ok(number as Self)
    }
}

impl Encode for bool {
    fn encode(self, _: &mut Vm) -> Converted<Value> {
        Ok(Value::bool(self))
    }
}

impl Decode for bool {
    fn decode(vm: &mut Vm, value: Value) -> Converted<Self> {
        match value {
            Value::TRUE => Ok(true),
            Value::FALSE => Ok(false),
            _ => Err(ConvertError::mismatch(vm, value, "bool")),
        }
    }
}

impl Encode for &str {
    fn encode(self, vm: &mut Vm) -> Converted<Value> {
        Ok(vm.heap.alloc_str(self)?)
    }
}

impl Encode for String {
    fn encode(self, vm: &mut Vm) -> Converted<Value> {
        self.as_str().encode(vm)
    }
}

impl Encode for &String {
    fn encode(self, vm: &mut Vm) -> Converted<Value> {
        self.as_str().encode(vm)
    }
}

impl Decode for String {
    fn decode(vm: &mut Vm, value: Value) -> Converted<Self> {
        vm.heap
            .str(value)
            .map(|s| s.as_str().to_owned())
            .ok_or_else(|| ConvertError::mismatch(vm, value, "str"))
    }
}

impl Encode for Bytes {
    fn encode(self, vm: &mut Vm) -> Converted<Value> {
        vm.reserve(self.0.len())?;
        Ok(bytes::try_new(vm, self.0)?)
    }
}

impl Decode for Bytes {
    fn decode(vm: &mut Vm, value: Value) -> Converted<Self> {
        vm.heap
            .get::<heap::Bytes>(value)
            .map(|b| Self(b.data.to_vec()))
            .ok_or_else(|| ConvertError::mismatch(vm, value, "bytes"))
    }
}

impl Encode for () {
    fn encode(self, _: &mut Vm) -> Converted<Value> {
        Ok(Value::NONE)
    }
}

impl Decode for () {
    fn decode(vm: &mut Vm, value: Value) -> Converted<Self> {
        if value == Value::NONE {
            Ok(())
        } else {
            Err(ConvertError::mismatch(vm, value, "None"))
        }
    }
}

impl Encode for EmptyTuple {
    fn encode(self, vm: &mut Vm) -> Converted<Value> {
        Ok(vm.heap.alloc_tuple(&[])?)
    }
}

impl Decode for EmptyTuple {
    fn decode(vm: &mut Vm, value: Value) -> Converted<Self> {
        match vm.tuple(value) {
            Some([]) => Ok(Self),
            _ => Err(ConvertError::mismatch(vm, value, "empty tuple")),
        }
    }
}

impl Encode for &Handle {
    fn encode(self, vm: &mut Vm) -> Converted<Value> {
        vm.interpreter
            .handles
            .resolve(self)
            .map_err(ConvertError::Host)
    }
}

impl Encode for Handle {
    fn encode(self, vm: &mut Vm) -> Converted<Value> {
        (&self).encode(vm)
    }
}

impl Decode for Handle {
    fn decode(vm: &mut Vm, value: Value) -> Converted<Self> {
        let interpreter = &mut vm.interpreter;
        Ok(interpreter.handles.insert(value, &mut interpreter.memory)?)
    }
}
