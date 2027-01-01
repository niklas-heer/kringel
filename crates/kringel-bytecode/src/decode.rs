//! Reads a program from bytes. The bytes may be damaged in any way.

use crate::{
    BYTES_CONSTANT, Constant, ELLIPSIS_CONSTANT, ExceptionHandler, FALSE_CONSTANT, FLOAT_CONSTANT,
    Function, FunctionKind, INT_CONSTANT, Instruction, LineEntry, LoadError, MAGIC, NONE_CONSTANT,
    Op, Program, STR_CONSTANT, TRUE_CONSTANT, TUPLE_CONSTANT, VERSION,
};

// The fewest bytes that one list entry can take.
const TEXT_SIZE: usize = 4;
const INDEX_SIZE: usize = 4;
const CONSTANT_SIZE: usize = 1;
const FUNCTION_SIZE: usize = 46;
const HANDLER_SIZE: usize = 16;
const INSTRUCTION_SIZE: usize = 7;
const LINE_SIZE: usize = 8;

impl Program {
    /// Reads a compiled file.
    ///
    /// This checks only that the bytes have the right form. Jump targets,
    /// registers and indexes can still be wrong until [`Program::verify`]
    /// checks them.
    ///
    /// # Errors
    ///
    /// Returns an error if the bytes are not a complete file in the current format.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, LoadError> {
        let rest = bytes.strip_prefix(MAGIC).ok_or(LoadError::NotKringel)?;
        let mut reader = Reader { rest };
        let found = reader.u16()?;
        if found != VERSION {
            return Err(LoadError::Version { found });
        }
        let program = Self {
            file_name: reader.text()?,
            globals: reader.list(TEXT_SIZE, Reader::text)?,
            names: reader.list(TEXT_SIZE, Reader::text)?,
            constants: reader.list(CONSTANT_SIZE, Reader::constant)?,
            functions: reader.list(FUNCTION_SIZE, Reader::function)?,
        };
        if reader.rest.is_empty() {
            Ok(program)
        } else {
            Err(LoadError::Invalid(format!(
                "{} extra bytes at the end",
                reader.rest.len()
            )))
        }
    }
}

struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    fn constant(&mut self) -> Result<Constant, LoadError> {
        match self.u8()? {
            NONE_CONSTANT => Ok(Constant::None),
            FALSE_CONSTANT => Ok(Constant::False),
            TRUE_CONSTANT => Ok(Constant::True),
            ELLIPSIS_CONSTANT => Ok(Constant::Ellipsis),
            STR_CONSTANT => Ok(Constant::Str(self.text()?)),
            BYTES_CONSTANT => {
                let length = self.length()?;
                Ok(Constant::Bytes(self.bytes(length)?.to_vec()))
            }
            INT_CONSTANT => Ok(Constant::Int(self.text()?)),
            FLOAT_CONSTANT => Ok(Constant::Float(self.array().map(u64::from_le_bytes)?)),
            TUPLE_CONSTANT => Ok(Constant::Tuple(self.list(INDEX_SIZE, Self::u32)?)),
            kind => Err(LoadError::Invalid(format!("unknown constant kind {kind}"))),
        }
    }

    fn function(&mut self) -> Result<Function, LoadError> {
        Ok(Function {
            kind: match self.u8()? {
                0 => FunctionKind::Plain,
                1 => FunctionKind::Generator,
                2 => FunctionKind::Coroutine,
                kind => return Err(LoadError::Invalid(format!("unknown function kind {kind}"))),
            },
            name: self.text()?,
            qualified_name: self.text()?,
            doc: if self.flag()? {
                Some(self.text()?)
            } else {
                None
            },
            positional_only: self.u16()?,
            positional: self.u16()?,
            keyword_only: self.u16()?,
            has_rest: self.flag()?,
            has_keywords: self.flag()?,
            registers: self.u16()?,
            locals: self.list(TEXT_SIZE, Self::text)?,
            first_free: self.u16()?,
            free: self.list(TEXT_SIZE, Self::text)?,
            sites: self.list(INDEX_SIZE, Self::u32)?,
            instructions: self.list(INSTRUCTION_SIZE, Self::instruction)?,
            lines: self.list(LINE_SIZE, Self::line)?,
            handlers: self.list(HANDLER_SIZE, Self::handler)?,
        })
    }

    fn handler(&mut self) -> Result<ExceptionHandler, LoadError> {
        Ok(ExceptionHandler {
            start: self.u32()?,
            end: self.u32()?,
            target: self.u32()?,
            exc: self.u16()?,
            keep: self.u16()?,
        })
    }

    fn instruction(&mut self) -> Result<Instruction, LoadError> {
        let byte = self.u8()?;
        let op = Op::from_byte(byte)
            .ok_or_else(|| LoadError::Invalid(format!("unknown instruction {byte}")))?;
        Ok(Instruction::abc(op, self.u16()?, self.u16()?, self.u16()?))
    }

    fn line(&mut self) -> Result<LineEntry, LoadError> {
        Ok(LineEntry {
            start: self.u32()?,
            line: self.u32()?,
        })
    }

    /// Reads a length and that many entries of at least `entry_size` bytes each.
    fn list<T>(
        &mut self,
        entry_size: usize,
        read: impl Fn(&mut Self) -> Result<T, LoadError>,
    ) -> Result<Vec<T>, LoadError> {
        let length = self.length()?;
        // A damaged length must not reserve more memory than the file can fill.
        if length > self.rest.len().div_euclid(entry_size) {
            return Err(LoadError::Truncated);
        }
        let mut entries = Vec::with_capacity(length);
        for _ in 0..length {
            entries.push(read(self)?);
        }
        Ok(entries)
    }

    fn text(&mut self) -> Result<String, LoadError> {
        let length = self.length()?;
        let bytes = self.bytes(length)?;
        str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| LoadError::Invalid("text is not UTF-8".to_owned()))
    }

    fn length(&mut self) -> Result<usize, LoadError> {
        usize::try_from(self.u32()?).map_err(|_| LoadError::Truncated)
    }

    fn flag(&mut self) -> Result<bool, LoadError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            byte => Err(LoadError::Invalid(format!("{byte} is not a flag"))),
        }
    }

    fn u8(&mut self) -> Result<u8, LoadError> {
        self.array().map(u8::from_le_bytes)
    }

    fn u16(&mut self) -> Result<u16, LoadError> {
        self.array().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Result<u32, LoadError> {
        self.array().map(u32::from_le_bytes)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], LoadError> {
        let (array, rest) = self.rest.split_first_chunk().ok_or(LoadError::Truncated)?;
        self.rest = rest;
        Ok(*array)
    }

    fn bytes(&mut self, length: usize) -> Result<&'a [u8], LoadError> {
        let (bytes, rest) = self
            .rest
            .split_at_checked(length)
            .ok_or(LoadError::Truncated)?;
        self.rest = rest;
        Ok(bytes)
    }
}
