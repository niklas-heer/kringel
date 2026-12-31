//! Turns the errors of Ruff's parser into those of Kringel.

use ruff_python_ast::token::TokenKind;
use ruff_python_ast::visitor::{Visitor, walk_expr, walk_stmt};
use ruff_python_ast::{Expr, Mod, Stmt, StmtAssign, UnaryOp};
use ruff_python_parser::{LexicalErrorType, ParseError, ParseErrorType, Parsed};
use ruff_text_size::{Ranged, TextRange, TextSize};

use crate::{CompileError, CompileErrorKind, Source, indentation};

/// Returns the error with the class that `CPython` would use, or nothing if there are no
/// errors.
///
/// Most messages stay as they are. This replaces those that contain names from the
/// source code of Ruff or Rust, or that do not say what is wrong.
pub fn from_ruff(source: &Source<'_>, parsed: &Parsed<Mod>) -> Option<CompileError> {
    let error = parsed.errors().first()?;
    Some(describe(source, parsed.syntax(), error))
}

fn describe(source: &Source<'_>, tree: &Mod, error: &ParseError) -> CompileError {
    let start = error.location.start();
    if let Some((position, message)) = wrong_target(source, tree, error) {
        return source.syntax(position, message);
    }
    let message = match &error.error {
        ParseErrorType::UnexpectedIndentation => {
            // The location is the space before the code. It can have several lines.
            let end = error.location.end();
            return source.error(end, CompileErrorKind::Indentation, "unexpected indent");
        }
        ParseErrorType::Lexical(LexicalErrorType::IndentationError) => {
            return indentation::unknown_level(source, start);
        }
        // Ruff has no type for this error. A test notices if the text changes.
        ParseErrorType::OtherError(text) if text.starts_with("Expected an indented block") => {
            return source.error(start, CompileErrorKind::Indentation, text);
        }
        ParseErrorType::OtherError(text) if text.starts_with("Only single target") => {
            text.replacen('O', "o", 1)
        }
        ParseErrorType::OtherError(text) if text.starts_with("Bytes literal cannot be mixed") => {
            "cannot mix bytes and nonbytes literals".to_owned()
        }
        // This is the name of a keyword argument.
        ParseErrorType::OtherError(text) if text == "Expected a parameter name" => {
            wrong_keyword(source, error.location)
        }
        ParseErrorType::InvalidStarredExpressionUsage => {
            let before = source.text.get(..start.to_usize()).unwrap_or_default();
            // CPython has two messages for this.
            let verb = if before.trim_end().ends_with('(') {
                "cannot"
            } else {
                "can't"
            };
            format!("{verb} use starred expression here")
        }
        ParseErrorType::PositionalAfterKeywordArgument => {
            "positional argument follows keyword argument".to_owned()
        }
        ParseErrorType::PositionalAfterKeywordUnpacking => {
            "positional argument follows keyword argument unpacking".to_owned()
        }
        ParseErrorType::InvalidArgumentUnpackingOrder => {
            "iterable argument unpacking follows keyword argument unpacking".to_owned()
        }
        ParseErrorType::ExpectedToken { expected, found } => {
            format!("Expected {}, found {}", name(*expected), name(*found))
        }
        ParseErrorType::Lexical(LexicalErrorType::UnicodeError) => {
            "invalid escape sequence in a string".to_owned()
        }
        ParseErrorType::Lexical(LexicalErrorType::OtherError(text)) => {
            let number = source.text.get(start.to_usize()..).unwrap_or_default();
            wrong_number(number).unwrap_or_else(|| text.to_string())
        }
        ParseErrorType::ExpectedKeywordParam => {
            // For `*, **k`, the location is `**`.
            let (before, after) = source
                .text
                .split_at_checked(start.to_usize())
                .unwrap_or_default();
            let before = before.trim_end().strip_suffix(',').map(str::trim_end);
            let star = before
                .filter(|_| after.starts_with("**"))
                .and_then(|text| TextSize::of(text).checked_sub(TextSize::of('*')));
            let message = "named arguments must follow bare *";
            return source.syntax(star.unwrap_or(start), message);
        }
        other => {
            wrong_parameters(source, start, other).map_or_else(|| other.to_string(), str::to_owned)
        }
    };
    source.syntax(start, message)
}

/// Describes a target that cannot be assigned or deleted like `CPython`, and says where
/// it is.
fn wrong_target(source: &Source<'_>, tree: &Mod, error: &ParseError) -> Option<(TextSize, String)> {
    let start = error.location.start();
    if error.error == ParseErrorType::InvalidAnnotatedAssignmentTarget {
        let is_starred = source.text.get(start.to_usize()..)?.starts_with('*');
        let message = if is_starred {
            "invalid syntax"
        } else {
            "illegal target for annotation"
        };
        return Some((start, message.to_owned()));
    }
    let is_about_target = matches!(
        error.error,
        ParseErrorType::InvalidAssignmentTarget
            | ParseErrorType::InvalidNamedAssignmentTarget
            | ParseErrorType::InvalidAugmentedAssignmentTarget
            | ParseErrorType::InvalidDeleteTarget
    );
    let rest = source.text.get(start.to_usize()..).unwrap_or_default();
    let is_at_operator = AUGMENTED.iter().any(|operator| rest.starts_with(operator));
    if !is_about_target && !is_at_operator {
        return None;
    }
    let mut finder = TargetFinder {
        location: error.location,
        target: None,
        assignment: None,
        tuple: None,
    };
    if let Mod::Module(module) = tree {
        finder.visit_body(&module.body);
    }
    if !is_about_target {
        let message = "'tuple' is an illegal expression for augmented assignment";
        return Some((finder.tuple?, message.to_owned()));
    }
    let target = finder.target?;
    let kind = kind(target);
    let message = match error.error {
        ParseErrorType::InvalidNamedAssignmentTarget => {
            format!("cannot use assignment expressions with {kind}")
        }
        ParseErrorType::InvalidAugmentedAssignmentTarget => {
            format!("'{kind}' is an illegal expression for augmented assignment")
        }
        ParseErrorType::InvalidDeleteTarget => format!("cannot delete {kind}"),
        _ => {
            let is_like_comparison = finder
                .assignment
                .is_some_and(|assignment| could_be_comparison(source, assignment, target));
            if is_like_comparison {
                format!("cannot assign to {kind} here. Maybe you meant '==' instead of '='?")
            } else {
                format!("cannot assign to {kind}")
            }
        }
    };
    Some((start, message))
}

/// Describes what is before the `=` in a call, if it is not a name.
fn wrong_keyword(source: &Source<'_>, location: TextRange) -> String {
    let range = location.start().to_usize()..location.end().to_usize();
    match source.text.get(range).unwrap_or_default() {
        name @ ("None" | "True" | "False") => format!("cannot assign to {name}"),
        text if text.starts_with('*') => "cannot assign to iterable argument unpacking".to_owned(),
        _ => "expression cannot contain assignment, perhaps you meant \"==\"?".to_owned(),
    }
}

const AUGMENTED: [&str; 13] = [
    "+=", "-=", "*=", "/=", "//=", "%=", "@=", "&=", "|=", "^=", ">>=", "<<=", "**=",
];

/// Finds the expression at a location and the assignment around it.
struct TargetFinder<'ast> {
    location: TextRange,
    target: Option<&'ast Expr>,
    assignment: Option<&'ast StmtAssign>,
    /// The start of a tuple without brackets, if the location is between its elements.
    /// In `a, b += 1`, Ruff takes the operator for a missing comma.
    tuple: Option<TextSize>,
}

impl<'ast> Visitor<'ast> for TargetFinder<'ast> {
    fn visit_stmt(&mut self, statement: &'ast Stmt) {
        if !statement.range().contains_range(self.location) {
            return;
        }
        if let Stmt::Assign(assignment) = statement {
            self.assignment = Some(assignment);
        }
        if let Stmt::Expr(node) = statement
            && let Expr::Tuple(tuple) = &*node.value
            && !tuple.parenthesized
            && !tuple
                .elts
                .iter()
                .any(|element| element.range().contains_range(self.location))
        {
            self.tuple = Some(tuple.start());
        }
        walk_stmt(self, statement);
    }

    fn visit_expr(&mut self, expression: &'ast Expr) {
        if self.target.is_none() && expression.range() == self.location {
            self.target = Some(expression);
        } else {
            walk_expr(self, expression);
        }
    }
}

/// Returns true if `CPython` would suggest `==` for the wrong target of an assignment.
///
/// Its grammar looks for `a = b` between operands that `==` could compare.
fn could_be_comparison(source: &Source<'_>, assignment: &StmtAssign, target: &Expr) -> bool {
    let [only] = assignment.targets.as_slice() else {
        return false;
    };
    let last = match only {
        Expr::Tuple(tuple) if !tuple.parenthesized => tuple.elts.last(),
        _ => Some(only),
    };
    if last.map(Ranged::range) != Some(target.range()) {
        return false;
    }
    let is_excluded = matches!(
        target,
        Expr::Generator(_) | Expr::NoneLiteral(_) | Expr::BooleanLiteral(_)
    );
    // With brackets around it, everything is an operand.
    let between = target.end().to_usize()..assignment.value.start().to_usize();
    let between = source.text.get(between).unwrap_or_default();
    (between.contains(')') || is_operand(target) && !is_excluded)
        && (between.contains('(') || is_operand(first_operand(&assignment.value)))
}

/// Returns true for expressions that can be next to `==` without brackets.
const fn is_operand(expression: &Expr) -> bool {
    match expression {
        Expr::UnaryOp(operation) => !matches!(operation.op, UnaryOp::Not),
        Expr::BoolOp(_)
        | Expr::Compare(_)
        | Expr::If(_)
        | Expr::Lambda(_)
        | Expr::Starred(_)
        | Expr::Yield(_)
        | Expr::YieldFrom(_) => false,
        _ => true,
    }
}

/// Returns the part at the start of an expression that `==` would compare.
fn first_operand(mut expression: &Expr) -> &Expr {
    loop {
        let first = match expression {
            Expr::BoolOp(operation) => operation.values.first(),
            Expr::Compare(comparison) => comparison.operands.first(),
            Expr::If(choice) => Some(&*choice.body),
            Expr::Tuple(tuple) if !tuple.parenthesized => tuple.elts.first(),
            _ => None,
        };
        let Some(first) = first else {
            return expression;
        };
        expression = first;
    }
}

/// Returns the name that `CPython` uses for a kind of expression in its messages.
const fn kind(expression: &Expr) -> &'static str {
    match expression {
        Expr::BoolOp(_) | Expr::BinOp(_) | Expr::UnaryOp(_) => "expression",
        Expr::Named(_) => "named expression",
        Expr::Lambda(_) => "lambda",
        Expr::If(_) => "conditional expression",
        Expr::Dict(_) => "dict literal",
        Expr::Set(_) => "set display",
        Expr::ListComp(_) => "list comprehension",
        Expr::SetComp(_) => "set comprehension",
        Expr::DictComp(_) => "dict comprehension",
        Expr::Generator(_) => "generator expression",
        Expr::Await(_) => "await expression",
        Expr::Yield(_) | Expr::YieldFrom(_) => "yield expression",
        Expr::Compare(_) => "comparison",
        Expr::Call(_) => "function call",
        Expr::FString(_) => "f-string expression",
        Expr::TString(_) => "t-string expression",
        Expr::StringLiteral(_) | Expr::BytesLiteral(_) | Expr::NumberLiteral(_) => "literal",
        Expr::BooleanLiteral(literal) if literal.value => "True",
        Expr::BooleanLiteral(_) => "False",
        Expr::NoneLiteral(_) => "None",
        Expr::EllipsisLiteral(_) => "ellipsis",
        Expr::Attribute(_) => "attribute",
        Expr::Subscript(_) => "subscript",
        Expr::Slice(_) => "slice",
        Expr::Starred(_) => "starred",
        Expr::Name(_) => "name",
        Expr::List(_) => "list",
        Expr::Tuple(_) => "tuple",
        Expr::IpyEscapeCommand(_) => "IPython command",
    }
}

/// Returns the message of `CPython` for wrong parameters of a function or `lambda`.
fn wrong_parameters(
    source: &Source<'_>,
    start: TextSize,
    error: &ParseErrorType,
) -> Option<&'static str> {
    Some(match error {
        ParseErrorType::NonDefaultParamAfterDefaultParam => {
            "parameter without a default follows parameter with a default"
        }
        ParseErrorType::ParamAfterVarKeywordParam => "arguments cannot follow var-keyword argument",
        ParseErrorType::VarParameterWithDefault => {
            // The error is at the `=`. An annotation can come before that.
            let before = source.text.get(..start.to_usize())?.trim_end();
            let is_name = |character: char| character == '_' || character.is_alphanumeric();
            let before_name = before.trim_end_matches(is_name).trim_end();
            if before_name.ends_with("**") {
                "var-keyword argument cannot have default value"
            } else if before_name.ends_with('*') {
                "var-positional argument cannot have default value"
            } else {
                return None;
            }
        }
        // Ruff has no types for these. A test notices if the texts change.
        ParseErrorType::OtherError(text) => match text.as_str() {
            "Only one '*' parameter allowed" | "Only one '*' separator allowed" => {
                "* argument may appear only once"
            }
            "Only one '/' separator allowed" => "/ may appear only once",
            "'/' parameter must appear before '*' parameter" => "/ must be ahead of *",
            "Position-only parameter separator not allowed as first parameter" => {
                "at least one argument must precede /"
            }
            _ => return None,
        },
        _ => return None,
    })
}

/// Returns the name of a token for users.
fn name(token: TokenKind) -> String {
    match token {
        TokenKind::FStringStart | TokenKind::FStringMiddle => "f-string".to_owned(),
        TokenKind::FStringEnd => "end of f-string".to_owned(),
        TokenKind::TStringStart | TokenKind::TStringMiddle => "t-string".to_owned(),
        TokenKind::TStringEnd => "end of t-string".to_owned(),
        TokenKind::Unknown => "invalid text".to_owned(),
        TokenKind::NonLogicalNewline => "newline".to_owned(),
        _ => token.to_string(),
    }
}

/// Describes a number like `CPython`. The text starts where Ruff found the problem.
fn wrong_number(text: &str) -> Option<String> {
    // Ruff reports `1._5` at the underscore.
    if text.starts_with('_') {
        return Some("invalid decimal literal".to_owned());
    }
    let digits = text.strip_prefix('0')?;
    let kind = match digits.chars().next()? {
        'x' | 'X' => "hexadecimal",
        'o' | 'O' => "octal",
        'b' | 'B' => "binary",
        _ => return None,
    };
    let digits = digits.get(1..)?;
    let first = digits.strip_prefix('_').unwrap_or(digits).chars().next();
    Some(match first {
        // Ruff only stops at a digit that is too large.
        Some(digit) if digit.is_ascii_digit() && kind != "hexadecimal" => {
            format!("invalid digit '{digit}' in {kind} literal")
        }
        _ => format!("invalid {kind} literal"),
    })
}
