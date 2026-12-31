//! Writes a program to bytes.

use crate::{Constant, Function, INT_CONSTANT, Instruction, MAGIC, Program, STR_CONSTANT, VERSION};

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
    let (kind, text) = match constant {
        Constant::Str(text) => (STR_CONSTANT, text),
        Constant::Int(digits) => (INT_CONSTANT, digits),
    };
    out.push(kind);
    write_text(out, text);
}

fn write_function(out: &mut Vec<u8>, function: &Function) {
    write_text(out, &function.name);
    write_u16(out, function.parameters);
    write_u16(out, function.registers);
    write_texts(out, &function.locals);
    write_length(out, function.instructions.len());
    for instruction in &function.instructions {
        write_instruction(out, *instruction);
    }
    write_length(out, function.lines.len());
    for entry in &function.lines {
        write_u32(out, entry.start);
        write_u32(out, entry.line);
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
    write_length(out, text.len());
    out.extend_from_slice(text.as_bytes());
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
