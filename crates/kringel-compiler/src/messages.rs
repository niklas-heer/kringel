//! Turns the errors of Ruff's parser into those of Kringel.

use ruff_python_ast::token::{Token, TokenKind, Tokens};
use ruff_python_ast::visitor::{Visitor, walk_expr, walk_parameters, walk_stmt};
use ruff_python_ast::{Expr, Mod, Parameters, Stmt, StmtAssign, UnaryOp};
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
    Some(describe(source, parsed, error))
}

fn describe(source: &Source<'_>, parsed: &Parsed<Mod>, error: &ParseError) -> CompileError {
    let start = error.location.start();
    if let Some((position, message)) = wrong_target(source, parsed.syntax(), error) {
        if position == start {
            return source.syntax_range(error.location, message);
        }
        return source.syntax(position, message);
    }
    let expression = matches!(parsed.syntax(), Mod::Expression(_));
    if error.error == ParseErrorType::UnexpectedIndentation
        || expression
            && parsed
                .tokens()
                .first()
                .is_some_and(|token| token.kind() == TokenKind::Indent)
    {
        // The indentation can span several lines. Python points at its last space.
        let mut diagnostic = source.error(
            error.location.end(),
            CompileErrorKind::Indentation,
            "unexpected indent",
        );
        if let Some(location) = &mut diagnostic.location {
            location.offset = location.offset.saturating_sub(1);
            location.end_offset = -1;
        }
        return diagnostic;
    }
    let message = match &error.error {
        ParseErrorType::Lexical(LexicalErrorType::IndentationError) => {
            return indentation::unknown_level(source, start);
        }
        // Ruff has no type for this error. A test notices if the text changes.
        ParseErrorType::OtherError(text) if text.starts_with("Expected an indented block") => {
            return missing_block(source, parsed.tokens(), error.location, text);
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
            return invalid_star(source, parsed.tokens(), error.location);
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
            let position = missing_parameter(source, parsed, start);
            return source.syntax(position, "named arguments must follow bare *");
        }
        other => wrong_parameters(parsed, error).map_or_else(|| other.to_string(), str::to_owned),
    };
    let mut diagnostic = source.syntax_range(error.location, message);
    if let Some(location) = &mut diagnostic.location {
        location.message = python_message(&error.error).map(str::to_owned);
        // At end of input the expression grammar has no implicit newline token.
        if expression && start.to_usize() == source.text.len() {
            location.line = source.line(start.checked_sub(TextSize::new(1)).unwrap_or_default());
            if source.text.is_empty() {
                location.line = 0;
            }
            location.end_line = location.line;
            location.offset = 0;
            location.end_offset = 0;
        }
    }
    diagnostic
}

/// Keep Ruff's more detailed explanations for the command line.
fn python_message(error: &ParseErrorType) -> Option<&'static str> {
    match error {
        ParseErrorType::ExpectedExpression
        | ParseErrorType::UnexpectedExpressionToken
        | ParseErrorType::SimpleStatementsOnSameLine
        | ParseErrorType::SimpleAndCompoundStatementOnSameLine
        | ParseErrorType::Lexical(LexicalErrorType::UnrecognizedToken { .. }) => {
            Some("invalid syntax")
        }
        ParseErrorType::OtherError(text) if text.starts_with("Expected an identifier") => {
            Some("invalid syntax")
        }
        ParseErrorType::ExpectedToken {
            expected: TokenKind::Colon,
            found: TokenKind::Newline,
        } => Some("expected ':'"),
        ParseErrorType::ExpectedToken {
            expected: TokenKind::Colon,
            ..
        } => Some("invalid syntax"),
        _ => None,
    }
}

fn invalid_star(source: &Source<'_>, tokens: &Tokens, range: TextRange) -> CompileError {
    let previous = tokens
        .before(range.start())
        .iter()
        .rev()
        .find(|token| !token.kind().is_trivia())
        .map(Token::kind);
    let before = source
        .text
        .get(..range.start().to_usize())
        .unwrap_or_default();
    let verb = if before.trim_end().ends_with('(') {
        "cannot"
    } else {
        "can't"
    };
    let message = format!("{verb} use starred expression here");
    // After an operator, the star alone is already a syntax error.
    if previous.is_some_and(|kind| {
        kind.is_arithmetic()
            || kind.is_bitwise_or_shift()
            || matches!(kind, TokenKind::And | TokenKind::Or | TokenKind::Not)
    }) {
        let mut diagnostic = source.syntax(range.start(), message);
        if let Some(location) = &mut diagnostic.location {
            location.message = Some("invalid syntax".to_owned());
        }
        return diagnostic;
    }
    source.syntax_range(range, message)
}

fn missing_block(
    source: &Source<'_>,
    tokens: &Tokens,
    range: TextRange,
    text: &str,
) -> CompileError {
    let mut diagnostic = source.syntax_range(range, text);
    diagnostic.kind = CompileErrorKind::Indentation;
    if let Some(location) = &mut diagnostic.location {
        // A clause can span lines or be followed by comments before the next statement.
        let header = tokens
            .before(range.start())
            .iter()
            .rev()
            .skip_while(|token| token.kind() != TokenKind::Colon)
            .take_while(|token| {
                !matches!(
                    token.kind(),
                    TokenKind::Newline | TokenKind::Indent | TokenKind::Dedent
                )
            })
            .last()
            .map_or(location.line, |token| source.line(token.start()));
        let clause = text
            .trim_start_matches("Expected an indented block after ")
            .replace("`class` definition", "class definition")
            .replace(" clause", " statement")
            .replace(" block", " statement")
            .replace('`', "'");
        location.message = Some(format!(
            "expected an indented block after {clause} on line {header}"
        ));
        let start = range.start().to_usize();
        if start == source.text.len() || source.text.as_bytes().get(start) == Some(&b'\n') {
            let last = source.text.strip_suffix('\n').unwrap_or(&source.text);
            let end = TextSize::try_from(last.len()).unwrap_or_default();
            location.line = source.line(end);
            location.offset = source.offset(location.line, end);
            location.end_line = location.line;
            location.end_offset = -1;
        }
    }
    diagnostic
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
fn wrong_parameters(parsed: &Parsed<Mod>, error: &ParseError) -> Option<&'static str> {
    let start = error.location.start();
    let text = match &error.error {
        ParseErrorType::NonDefaultParamAfterDefaultParam => {
            return Some("parameter without a default follows parameter with a default");
        }
        ParseErrorType::ParamAfterVarKeywordParam => {
            return Some("arguments cannot follow var-keyword argument");
        }
        ParseErrorType::VarParameterWithDefault => {
            // The error is at the `=`.
            let keywords = parameters_at(parsed, start)?.kwarg.as_ref();
            let is_keywords = keywords.is_some_and(|parameter| parameter.end() <= start);
            return Some(if is_keywords {
                "var-keyword argument cannot have default value"
            } else {
                "var-positional argument cannot have default value"
            });
        }
        ParseErrorType::OtherError(text) => text.as_str(),
        _ => return None,
    };
    let is_last = || {
        let after = parsed.tokens().after(error.location.end());
        let next = after.iter().map(Token::kind).find(|kind| !kind.is_trivia());
        matches!(next, Some(TokenKind::Rpar | TokenKind::Colon))
    };
    // Ruff has no types for these. A test notices if the texts change.
    Some(match text {
        "Only one '*' parameter allowed" => "* argument may appear only once",
        "Only one '*' separator allowed"
        | "Keyword-only parameter separator not allowed after '*' parameter" => {
            if is_last() {
                "invalid syntax"
            } else {
                "* argument may appear only once"
            }
        }
        "Only one '/' separator allowed" => "/ may appear only once",
        "'/' parameter must appear before '*' parameter" => "/ must be ahead of *",
        "Position-only parameter separator not allowed as first parameter" => {
            if bare_star(parsed.tokens(), start).is_some() {
                "/ must be ahead of *"
            } else if is_last() {
                "invalid syntax"
            } else {
                "at least one argument must precede /"
            }
        }
        _ => return None,
    })
}

/// Returns where the `*` is if there is only `*,` before a parameter.
fn bare_star(tokens: &Tokens, parameter: TextSize) -> Option<TextSize> {
    let before = tokens.before(parameter).iter().rev();
    let mut before = before.filter(|token| !token.kind().is_trivia());
    before
        .next()
        .filter(|token| token.kind() == TokenKind::Comma)?;
    let star = before.next()?;
    (star.kind() == TokenKind::Star).then(|| star.start())
}

/// Returns where `CPython` reports that no name follows a bare `*`. The error of Ruff
/// is at the `*`, or at the `**` after it.
fn missing_parameter(source: &Source<'_>, parsed: &Parsed<Mod>, start: TextSize) -> TextSize {
    let tokens = parsed.tokens();
    let is_function = parameters_at(parsed, start)
        .and_then(|parameters| source.text.get(parameters.start().to_usize()..))
        .is_some_and(|text| text.starts_with('('));
    if is_function {
        return bare_star(tokens, start).unwrap_or(start);
    }
    // In a `lambda`, it is what stands there instead of the name.
    let mut tokens = tokens.after(start).iter();
    tokens
        .find(|token| matches!(token.kind(), TokenKind::DoubleStar | TokenKind::Colon))
        .map_or(start, Ranged::start)
}

/// Returns the innermost parameters around a position.
fn parameters_at(parsed: &Parsed<Mod>, position: TextSize) -> Option<&Parameters> {
    let mut finder = ParametersFinder {
        position,
        parameters: None,
    };
    if let Mod::Module(module) = parsed.syntax() {
        finder.visit_body(&module.body);
    }
    finder.parameters
}

struct ParametersFinder<'ast> {
    position: TextSize,
    parameters: Option<&'ast Parameters>,
}

impl<'ast> Visitor<'ast> for ParametersFinder<'ast> {
    fn visit_parameters(&mut self, parameters: &'ast Parameters) {
        if parameters.range().contains_inclusive(self.position) {
            self.parameters = Some(parameters);
            walk_parameters(self, parameters);
        }
    }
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
