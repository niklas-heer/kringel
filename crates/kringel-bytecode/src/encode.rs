//! Writes a program to bytes.

use crate::{
    BYTES_CONSTANT, Constant, ELLIPSIS_CONSTANT, FALSE_CONSTANT, FLOAT_CONSTANT, Function,
    INT_CONSTANT, Instruction, MAGIC, NONE_CONSTANT, Program, STR_CONSTANT, TRUE_CONSTANT,
    TUPLE_CONSTANT, VERSION,
};

impl Program {
    /// Writes the compiled file.
    ///
    /// The format cannot hold a list or text with more than `u32::MAX` entries or bytes.
    /// A longer one produces an invalid file.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        write_u16(&mut out, VERSION);
        write_text(&mut out, &self.file_name);
        write_texts(&mut out, &self.globals);
        write_texts(&mut out, &self.names);
        write_length(&mut out, self.constants.len());
        for constant in &self.constants {
            write_constant(&mut out, constant);
        }
        write_length(&mut out, self.functions.len());
        for function in &self.functions {
            write_function(&mut out, function);
        }
        out
    }
}

fn write_constant(out: &mut Vec<u8>, constant: &Constant) {
    match constant {
        Constant::None => out.push(NONE_CONSTANT),
        Constant::False => out.push(FALSE_CONSTANT),
        Constant::True => out.push(TRUE_CONSTANT),
        Constant::Ellipsis => out.push(ELLIPSIS_CONSTANT),
        Constant::Str(text) => {
            out.push(STR_CONSTANT);
            write_text(out, text);
        }
        Constant::Bytes(bytes) => {
            out.push(BYTES_CONSTANT);
            write_bytes(out, bytes);
        }
        Constant::Int(digits) => {
            out.push(INT_CONSTANT);
            write_text(out, digits);
        }
        Constant::Float(bits) => {
            out.push(FLOAT_CONSTANT);
            out.extend_from_slice(&bits.to_le_bytes());
        }
        Constant::Tuple(indexes) => {
            out.push(TUPLE_CONSTANT);
            write_indexes(out, indexes);
        }
    }
}

fn write_function(out: &mut Vec<u8>, function: &Function) {
    #[allow(
        clippy::as_conversions,
        reason = "FunctionKind has a u8 representation"
    )]
    out.push(function.kind as u8);
    write_text(out, &function.name);
    write_text(out, &function.qualified_name);
    write_flag(out, function.doc.is_some());
    if let Some(doc) = &function.doc {
        write_text(out, doc);
    }
    write_u16(out, function.positional_only);
    write_u16(out, function.positional);
    write_u16(out, function.keyword_only);
    write_flag(out, function.has_rest);
    write_flag(out, function.has_keywords);
    write_u16(out, function.registers);
    write_texts(out, &function.locals);
    write_u16(out, function.first_free);
    write_texts(out, &function.free);
    write_indexes(out, &function.sites);
    write_length(out, function.instructions.len());
    for instruction in &function.instructions {
        write_instruction(out, *instruction);
    }
    write_length(out, function.lines.len());
    for entry in &function.lines {
        write_u32(out, entry.start);
        write_u32(out, entry.line);
    }
    write_length(out, function.handlers.len());
    for handler in &function.handlers {
        write_u32(out, handler.start);
        write_u32(out, handler.end);
        write_u32(out, handler.target);
        write_u16(out, handler.exc);
        write_u16(out, handler.keep);
    }
}

fn write_instruction(out: &mut Vec<u8>, instruction: Instruction) {
    out.push(instruction.op.to_byte());
    write_u16(out, instruction.a);
    write_u16(out, instruction.b);
    write_u16(out, instruction.c);
}

fn write_texts(out: &mut Vec<u8>, texts: &[String]) {
    write_length(out, texts.len());
    for text in texts {
        write_text(out, text);
    }
}

fn write_text(out: &mut Vec<u8>, text: &str) {
    write_bytes(out, text.as_bytes());
}

fn write_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    write_length(out, bytes.len());
    out.extend_from_slice(bytes);
}

fn write_indexes(out: &mut Vec<u8>, indexes: &[u32]) {
    write_length(out, indexes.len());
    for index in indexes {
        write_u32(out, *index);
    }
}

fn write_flag(out: &mut Vec<u8>, flag: bool) {
    out.push(flag.into());
}

fn write_length(out: &mut Vec<u8>, length: usize) {
    // Ruff reads at most 4 GiB of source, so the compiler cannot reach this limit.
    write_u32(out, u32::try_from(length).unwrap_or(u32::MAX));
}

fn write_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn write_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}
