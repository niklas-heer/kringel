//! F-strings and their format specifications.

use kringel_bytecode::{Instruction, Op};
use ruff_python_ast::{
    ConversionFlag, ExprFString, FStringPartRef, InterpolatedElement, InterpolatedStringElement,
    InterpolatedStringElements,
};
use ruff_text_size::{Ranged, TextSize};

use super::expressions::MAX_OPERANDS;
use super::{Lowered, Lowering};
use crate::literals::{check_string, check_text};

/// How deep values can be in format specifications. This is the limit of `CPython`.
const MAX_SPECIFICATIONS: usize = 2;

/// A part of an f-string.
enum Piece<'ast> {
    Text(String),
    Value {
        element: &'ast InterpolatedElement,
        context: PieceContext,
    },
}

/// Where a part of an f-string is.
#[derive(Clone, Copy)]
struct PieceContext {
    /// If the f-string has an `r` before it.
    is_raw: bool,
    /// How many format specifications are around the part.
    depth: usize,
}

impl Lowering<'_> {
    pub fn f_string(&mut self, string: &ExprFString, target: u16) -> Lowered {
        let mut pieces = Vec::new();
        for part in &string.value {
            match part {
                FStringPartRef::Literal(literal) => {
                    check_string(self.module.source, literal)?;
                    add_text(&mut pieces, &literal.value);
                }
                FStringPartRef::FString(part) => {
                    let context = PieceContext {
                        is_raw: part.flags.prefix().is_raw(),
                        depth: 0,
                    };
                    self.add_pieces(&mut pieces, &part.elements, context)?;
                }
            }
        }
        self.join_pieces(string.start(), pieces, target)
    }

    /// Adds the parts of an f-string or of a format specification.
    fn add_pieces<'ast>(
        &self,
        pieces: &mut Vec<Piece<'ast>>,
        elements: &'ast InterpolatedStringElements,
        context: PieceContext,
    ) -> Lowered {
        for element in elements {
            match element {
                InterpolatedStringElement::Literal(text) => {
                    check_text(self.module.source, text.range, context.is_raw)?;
                    add_text(pieces, &text.value);
                }
                InterpolatedStringElement::Interpolation(element) => {
                    if context.depth > MAX_SPECIFICATIONS {
                        let message = "f-string: expressions nested too deeply";
                        return Err(self.syntax(element, message));
                    }
                    if let Some(text) = &element.debug_text {
                        add_text(pieces, text.as_str());
                    }
                    pieces.push(Piece::Value { element, context });
                }
            }
        }
        Ok(())
    }

    fn join_pieces(
        &mut self,
        position: TextSize,
        mut pieces: Vec<Piece<'_>>,
        target: u16,
    ) -> Lowered {
        if pieces.len() <= 1 {
            let piece = pieces.pop().unwrap_or_else(|| Piece::Text(String::new()));
            return self.piece(position, piece, target);
        }
        let mark = self.body.next_register;
        let first = self.register(mark, position)?;
        for piece in pieces {
            let count = self.body.next_register.saturating_sub(mark);
            if count >= MAX_OPERANDS {
                // This joins what is there, so that a long f-string needs few registers.
                let count = self.register(count, position)?;
                self.emit(
                    position,
                    Instruction::abc(Op::BuildString, first, first, count),
                )?;
                self.body.next_register = mark;
                self.push_register(position)?;
            }
            let register = self.register(self.body.next_register, position)?;
            self.piece(position, piece, register)?;
            self.push_register(position)?;
        }
        let count = self.body.next_register.saturating_sub(mark);
        let count = self.register(count, position)?;
        self.body.next_register = mark;
        self.emit(
            position,
            Instruction::abc(Op::BuildString, target, first, count),
        )
    }

    /// Writes one part of an f-string as text to a register.
    fn piece(&mut self, position: TextSize, piece: Piece<'_>, target: u16) -> Lowered {
        let (value, context) = match piece {
            Piece::Text(text) => return self.load_text(position, text, target),
            Piece::Value { element, context } => (element, context),
        };
        let conversion = match value.conversion {
            // `{x=}` shows the value like `repr`, but not with a specification.
            ConversionFlag::None if value.debug_text.is_some() && value.format_spec.is_none() => 2,
            ConversionFlag::None => 0,
            ConversionFlag::Str => 1,
            ConversionFlag::Repr => 2,
            ConversionFlag::Ascii => 3,
        };
        let mark = self.body.next_register;
        let (operand, options) = if let Some(specification) = &value.format_spec {
            let operand = self.push(&value.expression)?;
            let mut pieces = Vec::new();
            let context = PieceContext {
                depth: context.depth.saturating_add(1),
                ..context
            };
            self.add_pieces(&mut pieces, &specification.elements, context)?;
            let register = self.register(self.body.next_register, position)?;
            self.join_pieces(specification.start(), pieces, register)?;
            self.push_register(position)?;
            (operand, conversion | 0b100)
        } else {
            (self.operand(&value.expression)?, conversion)
        };
        self.body.next_register = mark;
        let instruction = Instruction::abc(Op::FormatValue, target, operand, options);
        self.emit(value.start(), instruction)
    }
}

/// Adds text to an f-string. Neighbouring texts become one.
fn add_text(pieces: &mut Vec<Piece<'_>>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(Piece::Text(last)) = pieces.last_mut() {
        last.push_str(text);
    } else {
        pieces.push(Piece::Text(text.to_owned()));
    }
}
