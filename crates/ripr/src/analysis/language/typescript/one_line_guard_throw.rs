//! RIPR-SPEC-0027 (#20478): `if (c) throw x;` on one line is read as its
//! braced spelling.
//!
//! When an edit keeps the guard and changes only the thrown statement, the
//! changed behavior is the throw, not the condition. Rather than teach every
//! error-path rule to look past the guard, the classifier is given a braced
//! view of the owner: the changed line holds the `throw` alone, and the guard's
//! `if (c) {` and `}` move onto the neighbouring lines, so no line number
//! changes. Every rule, including the ones that refuse a call that never
//! enters the guard, then runs exactly as for the braced form.
//!
//! The view is built only for a whitelisted shape and fails closed otherwise:
//! the diff replaces that one line of the file, the guard-entry rule can read
//! the guard, both sides are one `if` without `else` whose arm is a `throw` (bare or in a
//! one-statement block), the text before the `throw` is byte-identical, and
//! the `if` is alone on its line in a statement list of the owner. An
//! `exposed` reading of the view is kept only with [`entry_is_witnessed`],
//! which is stricter than the braced rules: see [`guard_runs_first`] and
//! [`literal_throw`].

use super::error_payload_guard::{ErrorChangeFacts, error_payload_credits};
use super::*;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    BinaryOperator, BindingPattern, BlockStatement, Expression, FormalParameters, FunctionBody,
    IfStatement, ObjectPropertyKind, PropertyKind, UnaryOperator, VariableDeclaration,
    VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;

/// The braced reading of one changed one-line guarded throw.
pub(crate) struct BracedGuardThrow {
    /// The owner with its guard spread over three lines.
    pub(crate) owner: TypeScriptOwner,
    /// The changed line of that owner: the `throw` statement.
    pub(crate) statement: String,
    /// The `throw` statement of the removed line.
    pub(crate) old_statement: String,
}

/// A one-line guarded throw cut into the guard before the `throw` statement,
/// the statement, and what follows it (a closing brace, a `//` comment).
struct GuardThrow<'a> {
    guard: &'a str,
    statement: &'a str,
    comment: &'a str,
}

pub(crate) fn braced_guard_throw(
    owner: &TypeScriptOwner,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
) -> Option<BracedGuardThrow> {
    let new_line = line_text.trim();
    let old_line = old_line_text?.trim();
    let new = guard_throw(&owner.file, new_line)?;
    let old = guard_throw(&owner.file, old_line)?;
    if new.guard != old.guard || new.statement == old.statement {
        return None;
    }
    let source = owner.source_text.as_deref()?;
    let offset = line.checked_sub(owner.source_start_line())?;
    let insertion = guard_insertion(&owner.file, source, offset, new_line, &new)?;

    let line_start: usize = source
        .split_inclusive('\n')
        .take(offset)
        .map(str::len)
        .sum();
    let line_end = line_start + source.get(line_start..)?.find('\n')?;
    let indent_len = source.get(line_start..line_end)?.len()
        - source.get(line_start..line_end)?.trim_start().len();
    let indent = source.get(line_start..line_start + indent_len)?;
    // `if (c) {` closes the previous statement's line and `}` opens the next
    // line, so the changed line keeps its number and holds the throw alone.
    let condition_end = new.guard.trim_end().trim_end_matches('{').trim_end();
    let separator = if insertion.needs_semicolon { ";" } else { "" };
    let mut view = String::with_capacity(source.len() + 16);
    view.push_str(source.get(..insertion.at)?);
    view.push_str(separator);
    view.push(' ');
    view.push_str(condition_end);
    view.push_str(" {");
    view.push_str(source.get(insertion.at..line_start)?);
    view.push_str(indent);
    view.push_str(new.statement);
    view.push_str("\n} ");
    view.push_str(source.get(line_end + 1..)?);

    // The view is for the guard-entry rule: give it only when that rule can
    // read the guard (it cannot in non-ASCII source, for one).
    super::guard_entry_guard::enclosing_conditions(&view, owner.start_line, line, new.statement)?;

    let mut owner = owner.clone();
    owner.source_text = Some(view);
    Some(BracedGuardThrow {
        owner,
        statement: new.statement.to_string(),
        old_statement: old.statement.to_string(),
    })
}

/// Whether some related error assertion proves that the changed `throw` runs,
/// escapes, and is told apart from the old one. All of these must hold:
///
/// - both throws are `throw [new] X(<string literal>)` and the decoded
///   message or the class differs ([`literal_throw`]);
/// - the guard runs before anything that could throw or catch
///   ([`guard_runs_first`]);
/// - that assertion calls the owner with literals under which every guard
///   holds and no earlier exit is taken;
/// - that assertion's own payload tells the two throws apart.
///
/// The guard-entry rule only withdraws credit it can disprove, so the braced
/// view may read `exposed` only with this proof.
pub(crate) fn entry_is_witnessed(
    view: &BracedGuardThrow,
    original: &TypeScriptOwner,
    line: usize,
    line_text: &str,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    use super::guard_entry_guard::{
        CallInputs, call_enters_arm, call_excludes_arm, early_exits_before, enclosing_conditions,
        parameter_defaults, parameter_shapes,
    };
    let (Some(old), Some(new)) = (
        literal_throw(&original.file, &view.old_statement),
        literal_throw(&original.file, &view.statement),
    ) else {
        return false;
    };
    let runs_first = original.source_text.as_deref().is_some_and(|source| {
        line.checked_sub(original.source_start_line())
            .is_some_and(|offset| guard_runs_first(&original.file, source, offset))
    });
    if !runs_first {
        return false;
    }
    let owner = &view.owner;
    let Some(source) = owner.source_text.as_deref() else {
        return false;
    };
    let Some(conditions) = enclosing_conditions(source, owner.start_line, line, &view.statement)
    else {
        return false;
    };
    // Earlier exits are read from the owner as written: the view puts the
    // guard's head on the line above, which the exit reader would refuse.
    let Some(exits) = original
        .source_text
        .as_deref()
        .and_then(|source| early_exits_before(source, original.start_line, line, line_text))
    else {
        return false;
    };
    let shapes = if owner.params.is_empty() {
        parameter_shapes(source).map(|shapes| (shapes.names, shapes.defaults, shapes.options))
    } else {
        parameter_defaults(source, &owner.params)
            .map(|defaults| (owner.params.clone(), defaults, Vec::new()))
    };
    let Some((params, defaults, options)) = shapes else {
        return false;
    };
    // The facts the witnessing payload must separate. A changed message is
    // judged as a message-only edit, so a pin of the class alone or of text
    // both messages hold does not count; a class-only edit must swap
    // built-in classes.
    let facts = if old.message_value != new.message_value {
        let statement = |literal: &str| format!("throw new {}({literal});", new.class);
        ErrorChangeFacts::read(
            Some(&statement(&old.message_source)),
            &statement(&new.message_source),
        )
    } else {
        ErrorChangeFacts::read(Some(&view.old_statement), &view.statement)
    };
    if old.message_value == new.message_value
        && (old.class == new.class || !facts.builtin_class_only)
    {
        return false;
    }
    let facts = facts.with_owner_source(
        Some(source),
        &params,
        &view.statement,
        Some(line),
        Some(owner.source_start_line()),
    );
    candidates.iter().any(|candidate| {
        if !matches!(
            candidate.relation,
            TypeScriptRelationKind::DirectOwnerCall
                | TypeScriptRelationKind::ImportAliasOwnerCall
                | TypeScriptRelationKind::ImportedOwnerCall
        ) {
            return false;
        }
        let test = candidate.test;
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        let receivers =
            unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
        test.assertions
            .iter()
            .filter(|assertion| {
                assertion.oracle_kind == OracleKind::ExactErrorVariant
                    && assertion.oracle_strength == OracleStrength::Strong
                    && assertion
                        .error_payload
                        .as_ref()
                        .is_some_and(|payload| error_payload_credits(payload, &facts))
            })
            .filter_map(|assertion| assertion.observed_expression.as_deref())
            .any(|observed| {
                names.iter().any(|name| {
                    !local_identifier_declared_in_test_body(&test.body_text, name)
                        && sole_owner_call(observed, name, &receivers).is_some_and(|arguments| {
                            let inputs = CallInputs {
                                owner_source: source,
                                params: &params,
                                defaults: &defaults,
                                options: &options,
                                arguments: &arguments,
                                test_file: &test.file,
                            };
                            arguments
                                .iter()
                                .all(|argument| is_literal_argument(&original.file, argument))
                                && call_enters_arm(&inputs, &conditions)
                                && exits.iter().all(|exit| call_excludes_arm(&inputs, exit))
                        })
                })
            })
    })
}

/// `throw [new] X(<one string literal>)`, the only throw whose whole
/// observable change a message or class pin can be checked against.
struct LiteralThrow {
    class: String,
    message_value: String,
    message_source: String,
}

fn literal_throw(file: &Path, statement: &str) -> Option<LiteralThrow> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, statement, source_type_for(file)).parse();
    if !parsed.errors.is_empty() || parsed.panicked {
        return None;
    }
    let [Statement::ThrowStatement(throw)] = parsed.program.body.as_slice() else {
        return None;
    };
    let (callee, arguments) = match &throw.argument {
        Expression::NewExpression(new) if new.type_arguments.is_none() => {
            (&new.callee, &new.arguments)
        }
        Expression::CallExpression(call) if call.type_arguments.is_none() && !call.optional => {
            (&call.callee, &call.arguments)
        }
        _ => return None,
    };
    let Expression::Identifier(class) = callee else {
        return None;
    };
    let [argument] = arguments.as_slice() else {
        return None;
    };
    let Some(Expression::StringLiteral(message)) = argument.as_expression() else {
        return None;
    };
    Some(LiteralThrow {
        class: class.name.to_string(),
        message_value: message.value.to_string(),
        message_source: statement
            .get(message.span.start as usize..message.span.end as usize)?
            .to_string(),
    })
}

/// What an expression may read without running any code.
#[derive(Clone, Copy)]
enum Inert<'n> {
    /// Literals only: a test's argument.
    Literal,
    /// Literals and reads of these bindings: a `const` / `let` initializer.
    Reads(&'n [String]),
    /// Also one-level member reads and operators: a guard condition.
    Condition(&'n [String]),
}

/// Whether evaluating `expression` can run no call, `new`, tag, `await`,
/// `yield` or assignment. A whitelist: any other expression is not inert.
fn is_inert(expression: &Expression<'_>, scope: Inert<'_>) -> bool {
    let inner = |expression: &Expression<'_>| is_inert(expression, scope);
    match expression {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::RegExpLiteral(_) => true,
        Expression::TemplateLiteral(template) => template.expressions.is_empty(),
        Expression::Identifier(identifier) => {
            let name = identifier.name.as_str();
            matches!(name, "undefined" | "NaN" | "Infinity")
                || match scope {
                    Inert::Literal => false,
                    Inert::Reads(names) | Inert::Condition(names) => {
                        names.iter().any(|known| known == name)
                    }
                }
        }
        Expression::ArrayExpression(array) => array
            .elements
            .iter()
            .all(|element| element.as_expression().is_some_and(inner)),
        Expression::ObjectExpression(object) => object.properties.iter().all(|property| {
            matches!(
                property,
                ObjectPropertyKind::ObjectProperty(property)
                    if property.kind == PropertyKind::Init
                        && !property.computed
                        && !property.method
                        && !property.shorthand
                        && inner(&property.value)
            )
        }),
        Expression::UnaryExpression(unary) => match unary.operator {
            UnaryOperator::UnaryNegation => {
                matches!(unary.argument, Expression::NumericLiteral(_))
            }
            UnaryOperator::LogicalNot | UnaryOperator::Typeof => {
                matches!(scope, Inert::Condition(_)) && inner(&unary.argument)
            }
            _ => false,
        },
        Expression::BinaryExpression(binary) => {
            matches!(scope, Inert::Condition(_))
                && !matches!(
                    binary.operator,
                    BinaryOperator::In | BinaryOperator::Instanceof
                )
                && inner(&binary.left)
                && inner(&binary.right)
        }
        Expression::LogicalExpression(logical) => {
            matches!(scope, Inert::Condition(_)) && inner(&logical.left) && inner(&logical.right)
        }
        Expression::ParenthesizedExpression(parens) => inner(&parens.expression),
        Expression::StaticMemberExpression(member) => {
            matches!(scope, Inert::Condition(_))
                && !member.optional
                && matches!(member.object, Expression::Identifier(_))
                && inner(&member.object)
        }
        _ => false,
    }
}

fn is_literal_argument(file: &Path, argument: &str) -> bool {
    let allocator = Allocator::default();
    Parser::new(&allocator, argument, source_type_for(file))
        .parse_expression()
        .is_ok_and(|expression| is_inert(&expression, Inert::Literal))
}

/// Whether the `if` on line `offset` of the owner is a direct statement of its
/// body that nothing runs before except inert declarations and `if` exits with
/// an inert condition. The owner must be a plain function or a `const` bound
/// to one, not `async` and not a generator: a helper that throws first, a
/// `try` around the guard, or a generator that never starts would each let a
/// pinned error pass or fail on both versions.
fn guard_runs_first(file: &Path, source: &str, offset: usize) -> bool {
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if !parsed.errors.is_empty() || parsed.panicked {
            return false;
        }
        let Some((params, body)) = parsed.program.body.first().and_then(plain_function) else {
            return false;
        };
        let mut names = Vec::new();
        if !inert_parameters(params, &mut names) {
            return false;
        }
        for statement in &body.statements {
            let start = statement.span().start as usize;
            let line = source
                .get(..start)
                .map(|before| before.matches('\n').count());
            match statement {
                Statement::IfStatement(branch) => {
                    if branch.alternate.is_some()
                        || !is_inert(&branch.test, Inert::Condition(&names))
                    {
                        return false;
                    }
                    if line == Some(offset) {
                        return true;
                    }
                    if !exits_at_once(&branch.consequent) {
                        return false;
                    }
                }
                Statement::EmptyStatement(_) => {}
                Statement::VariableDeclaration(declaration) => {
                    if !inert_declaration(declaration, &mut names) {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        false
    })
    .unwrap_or(false)
}

/// The parameters and body of the owner's one plain function.
fn plain_function<'p, 'a>(
    statement: &'p Statement<'a>,
) -> Option<(&'p FormalParameters<'a>, &'p FunctionBody<'a>)> {
    let function = |function: &'p oxc_ast::ast::Function<'a>| {
        (!function.r#async && !function.generator)
            .then(|| Some((&*function.params, &**function.body.as_ref()?)))
            .flatten()
    };
    // The owner source of a `const` arrow is the arrow expression alone; a
    // declared function's is the declaration without its `export`.
    match statement {
        Statement::FunctionDeclaration(declared) => function(declared),
        Statement::ExpressionStatement(expression) => match &expression.expression {
            Expression::ArrowFunctionExpression(arrow) => {
                (!arrow.r#async && !arrow.expression).then_some((&*arrow.params, &*arrow.body))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Whether binding the parameters runs no code, collecting their names.
fn inert_parameters(params: &FormalParameters<'_>, names: &mut Vec<String>) -> bool {
    struct Bindings<'n> {
        names: &'n mut Vec<String>,
        runs_code: bool,
    }
    impl<'a> Visit<'a> for Bindings<'_> {
        fn visit_binding_identifier(&mut self, identifier: &oxc_ast::ast::BindingIdentifier<'a>) {
            self.names.push(identifier.name.to_string());
        }

        fn visit_expression(&mut self, expression: &Expression<'a>) {
            self.runs_code |= !is_inert(expression, Inert::Literal);
        }
    }
    let mut bindings = Bindings {
        names,
        runs_code: false,
    };
    bindings.visit_formal_parameters(params);
    !bindings.runs_code
}

fn inert_declaration(declaration: &VariableDeclaration<'_>, names: &mut Vec<String>) -> bool {
    if !matches!(
        declaration.kind,
        VariableDeclarationKind::Const | VariableDeclarationKind::Let
    ) {
        return false;
    }
    declaration.declarations.iter().all(|declarator| {
        let BindingPattern::BindingIdentifier(id) = &declarator.id else {
            return false;
        };
        let inert = declarator
            .init
            .as_ref()
            .is_none_or(|init| is_inert(init, Inert::Reads(names)));
        names.push(id.name.to_string());
        inert
    })
}

/// Whether an arm is one `return` or `throw`, bare or in a block.
fn exits_at_once(arm: &Statement<'_>) -> bool {
    match arm {
        Statement::ReturnStatement(_) | Statement::ThrowStatement(_) => true,
        Statement::BlockStatement(block) => matches!(
            block.body.as_slice(),
            [Statement::ReturnStatement(_) | Statement::ThrowStatement(_)]
        ),
        _ => false,
    }
}

/// The arguments of `observed` when it is nothing but one call of the owner,
/// bare or as the body of a parameterless arrow (`() => price(1)`).
fn sole_owner_call(observed: &str, name: &str, receivers: &[String]) -> Option<Vec<String>> {
    let mut call = observed.trim();
    call = call.strip_prefix("async ").unwrap_or(call).trim_start();
    if let Some(body) = call.strip_prefix("()") {
        call = body.trim_start().strip_prefix("=>")?.trim();
        if let Some(block) = call.strip_prefix('{') {
            call = block
                .strip_suffix('}')?
                .trim()
                .trim_end_matches(';')
                .trim_end();
        }
    }
    call = call.strip_prefix("await ").unwrap_or(call).trim_start();
    let starts_with_owner = std::iter::once(String::new())
        .chain(receivers.iter().map(|receiver| format!("{receiver}.")))
        .any(|head| {
            call.strip_prefix(head.as_str())
                .and_then(|rest| rest.strip_prefix(name))
                .is_some_and(|rest| rest.trim_start().starts_with('('))
        });
    if !starts_with_owner || !call.ends_with(')') || call.contains(';') {
        return None;
    }
    // A second call of the owner, in an argument or chained on, is refused.
    let mut calls = owner_call_arguments(call, name, receivers);
    (calls.len() == 1).then(|| calls.remove(0))
}

/// The `throw` statement of a one-line guard, for matching a removed line
/// against its braced reading.
pub(crate) fn guarded_throw_statement<'a>(file: &Path, line: &'a str) -> Option<&'a str> {
    guard_throw(file, line.trim()).map(|parts| parts.statement)
}

fn guard_throw<'a>(file: &Path, line: &'a str) -> Option<GuardThrow<'a>> {
    if !line.starts_with("if") || !line.contains("throw") {
        return None;
    }
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, line, source_type_for(file)).parse();
    if !parsed.errors.is_empty() || parsed.panicked {
        return None;
    }
    let [Statement::IfStatement(branch)] = parsed.program.body.as_slice() else {
        return None;
    };
    let throw = guarded_throw(branch)?;
    let start = throw.start as usize;
    let end = throw.end as usize;
    let comment = line.get(branch.span.end as usize..)?.trim_start();
    if branch.span.start != 0 || !(comment.is_empty() || comment.starts_with("//")) {
        return None;
    }
    Some(GuardThrow {
        guard: line.get(..start)?,
        statement: line.get(start..end)?,
        comment: line.get(end..)?,
    })
}

/// The `throw` an `else`-less `if` runs, bare or alone in its block.
fn guarded_throw(branch: &IfStatement<'_>) -> Option<oxc_span::Span> {
    if branch.alternate.is_some() {
        return None;
    }
    match &branch.consequent {
        Statement::ThrowStatement(throw) => Some(throw.span),
        Statement::BlockStatement(block) => match block.body.as_slice() {
            [Statement::ThrowStatement(throw)] => Some(throw.span),
            _ => None,
        },
        _ => None,
    }
}

struct Insertion {
    /// Byte offset in the owner source after the previous statement, or after
    /// the enclosing block's `{`.
    at: usize,
    needs_semicolon: bool,
}

/// Where the guard can open on an earlier line: the changed `if` must be a
/// direct member of a function body or block of the owner, alone on its line.
/// A brace-less parent (`if (a)` on the line above), an `else`, a `case` list
/// or an unparsed owner gives `None`.
fn guard_insertion(
    file: &Path,
    source: &str,
    offset: usize,
    line: &str,
    parts: &GuardThrow<'_>,
) -> Option<Insertion> {
    if source.contains('\r') {
        return None;
    }
    let code = line.get(..line.len() - parts.comment.trim_start_matches([' ', '}', ';']).len())?;
    let code = code.trim_end().to_string();
    // A function or arrow parses as it stands; a method needs its container.
    for (open, close) in [("", ""), ("class __ripr {\n", "\n}"), ("({\n", "\n})")] {
        let wrapped = format!("{open}{source}{close}");
        let shift = open.len();
        let line_shift = open.matches('\n').count();
        let wanted_line = offset + line_shift;
        let code = code.clone();
        let found = parse_on_worker(file, &wrapped, move |file, wrapped, allocator| {
            let parsed = Parser::new(allocator, wrapped, source_type_for(file)).parse();
            if !parsed.errors.is_empty() || parsed.panicked {
                return None;
            }
            let mut finder = GuardFinder {
                source: wrapped,
                line: wanted_line,
                code: &code,
                found: None,
            };
            finder.visit_program(&parsed.program);
            Some(finder.found)
        })
        .ok()
        .flatten();
        if let Some(found) = found {
            return found.and_then(|insertion| {
                Some(Insertion {
                    at: insertion.at.checked_sub(shift)?,
                    ..insertion
                })
            });
        }
    }
    None
}

struct GuardFinder<'s> {
    source: &'s str,
    line: usize,
    code: &'s str,
    found: Option<Insertion>,
}

impl GuardFinder<'_> {
    /// Look for the changed `if` among `statements`, a list opened at `open`.
    fn scan(&mut self, open: u32, statements: &[Statement<'_>]) {
        let mut previous_end = None;
        for statement in statements {
            let span = statement.span();
            let (start, end) = (span.start as usize, span.end as usize);
            if matches!(statement, Statement::IfStatement(_)) && self.is_the_line(start, end) {
                let at = previous_end.unwrap_or(open as usize + 1);
                // The guard must move to an earlier line.
                if self
                    .source
                    .get(at..start)
                    .is_some_and(|between| between.contains('\n'))
                {
                    let ended = self.source.get(..at).is_some_and(|before| {
                        before.ends_with(';') || before.ends_with('{') || before.ends_with('}')
                    });
                    self.found = Some(Insertion {
                        at,
                        needs_semicolon: !ended,
                    });
                }
            }
            previous_end = Some(end);
        }
    }

    fn is_the_line(&self, start: usize, end: usize) -> bool {
        let Some(before) = self.source.get(..start) else {
            return false;
        };
        let line_start = before.rfind('\n').map_or(0, |at| at + 1);
        let tail = self.source.get(end..).unwrap_or_default();
        let tail = tail.split('\n').next().unwrap_or_default().trim_start();
        before.matches('\n').count() == self.line
            && before[line_start..].trim().is_empty()
            && self
                .source
                .get(start..end)
                .is_some_and(|text| text.trim_end_matches(';') == self.code.trim_end_matches(';'))
            && (tail.is_empty() || tail.starts_with("//"))
    }
}

impl<'a> Visit<'a> for GuardFinder<'_> {
    fn visit_function_body(&mut self, body: &FunctionBody<'a>) {
        self.scan(body.span.start, &body.statements);
        walk::walk_function_body(self, body);
    }

    fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
        self.scan(block.span.start, &block.body);
        walk::walk_block_statement(self, block);
    }
}
