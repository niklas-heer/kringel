//! Class statements.

use kringel_bytecode::{Instruction, Op};
use ruff_python_ast::StmtClassDef;
use ruff_text_size::{Ranged, TextSize};

use super::expressions::{Entry, Key, Sequence};
use super::functions::doc_string;
use super::{Lowered, Lowering};
use crate::CompileError;
use crate::scope::{Preparation, ScopeId};

impl Lowering<'_> {
    pub fn class(&mut self, class: &StmtClassDef) -> Lowered {
        let position = self.keyword_position("class", &class.name);
        if let Some(parameters) = &class.type_params {
            return Err(self.unsupported(&**parameters, "a type parameter"));
        }
        let mark = self.body.next_register;
        let decorators = self.decorators(&class.decorator_list)?;
        let target = self.definition_target(position, &class.name, &decorators)?;

        // `MakeClass` needs the body, the name, the bases and the keywords in a row.
        let first = if self.local(&class.name) == Some(target) {
            self.push_register(position)?
        } else {
            target
        };
        let scope = self.scope_of(class)?;
        let body = self.class_body(class, position, scope)?;
        self.make_function(position, first, body, scope, &[])?;
        self.push_text(position, &class.name)?;
        let keywords = class.keywords();
        self.check_keywords(keywords)?;
        let bases = self.register(self.body.next_register, position)?;
        self.sequence(position, Sequence::Tuple, class.bases(), bases)?;
        self.push_register(position)?;
        if !keywords.is_empty() {
            let entries: Vec<_> = keywords
                .iter()
                .map(|keyword| Entry {
                    key: keyword.arg.as_deref().map_or(Key::Spread, Key::Name),
                    value: &keyword.value,
                })
                .collect();
            let dictionary = self.register(self.body.next_register, position)?;
            self.mapping(position, &entries, Op::KeywordsUpdate, dictionary)?;
            self.push_register(position)?;
        }
        let has_keywords = u16::from(!keywords.is_empty());
        let instruction = Instruction::abc(Op::MakeClass, target, first, has_keywords);
        self.emit(position, instruction)?;

        let value = self.decorate(&decorators, target)?;
        self.body.next_register = mark;
        self.store_name(position, &class.name, value)
    }

    /// Compiles the function that fills the namespace. Returns its index.
    fn class_body(
        &mut self,
        class: &StmtClassDef,
        position: TextSize,
        scope: ScopeId,
    ) -> Result<usize, CompileError> {
        self.enter_scope(position, scope)?;
        let mark = self.body.next_register;
        let module = self.read_name(position, "__name__")?;
        self.store_name(position, "__module__", module)?;
        self.body.next_register = mark;
        let name = self.body.qualified_name.clone();
        self.store_text(position, "__qualname__", &name)?;
        self.create_annotations(position, &class.body)?;
        if let Some(doc) = doc_string(&class.body) {
            self.store_text(doc.start(), "__doc__", doc.value.to_str())?;
        }
        self.statements(&class.body)?;
        let end = class.body.last().map_or(position, Ranged::start);
        // Only the cell for `__class__` can be here. The class goes into it later.
        let preparations = &self.module.scopes.get(scope).preparations;
        let cell = preparations
            .iter()
            .find_map(|preparation| match preparation {
                Preparation::NewCell(cell) => Some(*cell),
                Preparation::WrapParameter(_) | Preparation::Unset(_) => None,
            });
        if let Some(cell) = cell {
            self.store_name(end, "__classcell__", cell)?;
        }
        self.leave_scope(end)
    }

    /// Assigns a text to a name.
    pub(super) fn store_text(&mut self, position: TextSize, name: &str, text: &str) -> Lowered {
        let mark = self.body.next_register;
        let register = self.push_text(position, text)?;
        self.body.next_register = mark;
        self.store_name(position, name, register)
    }
}
