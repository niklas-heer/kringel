//! The built-in functions.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::io::{self, Write};

use crate::error::{ErrorKind, Raised};
use crate::heap::{Function, Heap, NativeFunction};
use crate::int::int_to_string;
use crate::interpreter::{Codes, unset_error};
use crate::value::Value;

/// A function that is written in Rust.
pub struct BuiltInFunction {
    pub name: &'static str,
    pub code: BuiltInCode,
}

/// The code of a built-in function. It gets the arguments of the call.
pub type BuiltInCode = fn(&mut Context<'_>, &[Value]) -> Result<Value, Raised>;

/// The parts of the engine that a built-in function can use.
pub struct Context<'engine> {
    pub heap: &'engine Heap,
    pub codes: &'engine Codes,
    pub output: &'engine mut dyn Write,
}

pub static BUILT_INS: [BuiltInFunction; 1] = [BuiltInFunction {
    name: "print",
    code: print,
}];

fn print(context: &mut Context<'_>, arguments: &[Value]) -> Result<Value, Raised> {
    let mut line = String::new();
    let mut result = Ok(Value::NONE);
    for (index, &argument) in arguments.iter().enumerate() {
        if index > 0 {
            line.push(' ');
        }
        match to_text(context, argument) {
            Ok(text) => line.push_str(&text),
            Err(error) => {
                // CPython has already written the arguments before this one.
                result = Err(error);
                break;
            }
        }
    }
    if result.is_ok() {
        line.push('\n');
    }
    context
        .output
        .write_all(line.as_bytes())
        .map_err(|error| write_error(&error))?;
    result
}

/// Converts a value like `str()` in Python.
fn to_text<'text>(context: &'text Context<'_>, value: Value) -> Result<Cow<'text, str>, Raised> {
    let heap = context.heap;
    if let Some(text) = heap.str(value) {
        return Ok(text.as_str().into());
    }
    if let Some(function) = heap.get::<Function>(value) {
        let mut text = format!("<function {}", context.codes.name(function.code));
        if let Some(object) = value.as_heap_pointer() {
            // Writing to a string cannot fail.
            let _ = write!(text, " at {:#x}", object.addr());
        }
        text.push('>');
        return Ok(text.into());
    }
    if let Some(function) = heap.get::<NativeFunction>(value) {
        return Ok(format!("<built-in function {}>", function.function.name).into());
    }
    match value {
        Value::UNSET => Err(unset_error()),
        Value::NONE => Ok("None".into()),
        Value::FALSE => Ok("False".into()),
        Value::TRUE => Ok("True".into()),
        _ => int_to_string(heap, value).map(Cow::Owned),
    }
}

/// Describes a failed write like `CPython`.
fn write_error(error: &io::Error) -> Raised {
    let kind = if error.kind() == io::ErrorKind::BrokenPipe {
        ErrorKind::BrokenPipeError
    } else {
        ErrorKind::OSError
    };
    let mut message = error.to_string();
    if let Some(code) = error.raw_os_error() {
        // Rust puts the number at the end, and under Miri it does so twice.
        let suffix = format!(" (os error {code})");
        let text = message.trim_end_matches(&suffix);
        message = format!("[Errno {code}] {text}");
    }
    Raised::new(kind, message)
}

#[cfg(test)]
mod tests {
    use kringel_bytecode::is_missing_built_in;

    use super::BUILT_INS;

    /// The compiler would reject such a name, although the engine has it.
    #[test]
    fn no_built_in_is_also_listed_as_missing() {
        for function in &BUILT_INS {
            assert!(!is_missing_built_in(function.name), "{}", function.name);
        }
    }
}
