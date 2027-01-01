//! Absolute imports from the engine's registry.

use kringel_bytecode::{Instruction, Op};
use ruff_python_ast::{StmtImport, StmtImportFrom};
use ruff_text_size::Ranged;

use super::{Lowered, Lowering};

impl Lowering<'_> {
    fn module_index(&mut self, name: &str) -> usize {
        // Class-private names are mangled only for a single component.
        if name.contains('.') {
            self.module.names.index(name)
        } else {
            self.name_index(name)
        }
    }

    pub fn import(&mut self, node: &StmtImport) -> Lowered {
        let mark = self.body.next_register;
        let target = self.push_register(node.start())?;
        for alias in &node.names {
            let position = alias.start();
            let index = self.module_index(&alias.name);
            self.emit_index(position, Op::Import, target, index)?;
            let binding = if let Some(name) = &alias.asname {
                name.as_str()
            } else if let Some((parent, _)) = alias.name.split_once('.') {
                // Check the whole path before binding the top-level package.
                let index = self.module.names.index(parent);
                self.emit_index(position, Op::Import, target, index)?;
                parent
            } else {
                alias.name.as_str()
            };
            self.store_name(position, binding, target)?;
        }
        self.body.next_register = mark;
        Ok(())
    }

    pub fn import_from(&mut self, node: &StmtImportFrom) -> Lowered {
        let Some(name) = node.module.as_ref().filter(|_| node.level == 0) else {
            return Err(self.unsupported(node, "a relative import"));
        };
        if name.as_str() == "__future__" {
            return Err(self.unsupported(node, "a future import"));
        }
        let mark = self.body.next_register;
        let module = self.push_register(node.start())?;
        let target = self.push_register(node.start())?;
        let index = self.module_index(name);
        self.emit_index(node.start(), Op::Import, module, index)?;
        for alias in &node.names {
            if alias.name.as_str() == "*" {
                return Err(self.unsupported(node, "a star import"));
            }
            let position = alias.start();
            let member = self.mangle(&alias.name).into_owned();
            self.load_text(position, member, target)?;
            self.emit(
                position,
                Instruction::abc(Op::ImportFrom, target, module, target),
            )?;
            let binding = alias.asname.as_ref().unwrap_or(&alias.name);
            self.store_name(position, binding, target)?;
        }
        self.body.next_register = mark;
        Ok(())
    }
}
