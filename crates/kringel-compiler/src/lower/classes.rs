//! Class statements.

use ruff_python_ast::StmtClassDef;

use super::{Lowered, Lowering};

impl Lowering<'_> {
    #[expect(
        clippy::needless_pass_by_ref_mut,
        reason = "Task 8 creates instructions here"
    )]
    pub fn class(&mut self, class: &StmtClassDef) -> Lowered {
        Err(self.unsupported(class, "class"))
    }
}
