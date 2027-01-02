//! A changed default parameter value no call lets apply (#15393).
//!
//! `function isReadable(a, b, wcag2 = { level: 'AA', size: 'small' })` uses
//! its default only for a call that omits the third argument or passes
//! `undefined` there. When every call the related tests make passes a value
//! at that position that cannot be `undefined`, the changed default never
//! runs under the suite, so a strong oracle on those calls passes on both
//! versions. The rule only withdraws credit, and only on proof: this module
//! locates the one changed default and decides whether a call argument is
//! definitely not `undefined`; which calls exist is the classifier's glue.

use super::*;

/// Wrappers that let an owner's recorded source parse as a program: a
/// function or arrow declaration as-is, a class member inside a class body.
pub(super) const WRAPPERS: [(&str, &str); 2] = [("", ""), ("class __ripr_owner__ {\n", "\n}")];

/// What the edit does to the default value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DefaultEdit {
    /// `ms = 500` becomes `ms = 1000`.
    Moved,
    /// `ms: number` becomes `ms = 1000` (#21843).
    Added,
    /// `ms = 1000` becomes `ms: number`.
    Removed,
}

/// The one owner parameter whose default value the edit changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChangedDefault {
    /// Zero-based position in the owner's parameter list.
    pub(crate) index: usize,
    /// The parameter as written before its default (`wcag2`, `{ a, b }`).
    pub(crate) name: String,
    pub(crate) edit: DefaultEdit,
    /// #14817: every earlier parameter binds a plain identifier and has no
    /// default or one whose evaluation completes, so binding the earlier
    /// arguments cannot throw before this default is read. A destructured
    /// earlier parameter (`function f({ a }, b = 2)` called as
    /// `f(undefined)`) or a throwing earlier default (`a = boom()`) is not.
    pub(crate) earlier_bindings_complete: bool,
}

/// Default initializer text for every parameter, before and after the edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChangedDefaultBinding {
    pub(crate) change: ChangedDefault,
    pub(crate) old_defaults: Vec<Option<String>>,
    pub(crate) new_defaults: Vec<Option<String>>,
    /// The expression a call of the owner returns, when the owner is a plain
    /// synchronous function whose body is that one expression or `return`,
    /// however its lines are broken.
    pub(crate) returned_expression: Option<String>,
}

/// `Some` when the old and new owner sources (the changed 0-based line
/// `changed`, whose whole file line is `new_line`, replaced by `old_line`)
/// differ only in the default value of one parameter of the owner's own
/// signature, which may be there on one side only, and the changed line lies inside
/// that parameter. Any other difference, a rest parameter at or before that
/// position, or a parse failure yields `None`.
pub(crate) fn changed_default_parameter(
    file: &Path,
    owner_source: &str,
    changed: usize,
    new_line: &str,
    old_line: &str,
) -> Option<ChangedDefault> {
    changed_default_binding(file, owner_source, changed, new_line, old_line)
        .map(|binding| binding.change)
}

/// Like [`changed_default_parameter`], but also returns each parameter's old
/// and new default value text when present.
pub(crate) fn changed_default_binding(
    file: &Path,
    owner_source: &str,
    changed: usize,
    new_line: &str,
    old_line: &str,
) -> Option<ChangedDefaultBinding> {
    let (old_source, new_source) = owner_versions(owner_source, changed, new_line, old_line)?;
    let new_params = signature(file, &new_source)?;
    let old_params = signature(file, &old_source)?;
    if new_params.params.len() != old_params.params.len() {
        return None;
    }
    let mut changed_param: Option<usize> = None;
    for (index, (new, old)) in new_params.params.iter().zip(&old_params.params).enumerate() {
        if new.binding != old.binding {
            return None;
        }
        if new.default != old.default {
            if changed_param.is_some() {
                return None;
            }
            changed_param = Some(index);
        }
    }
    let index = changed_param?;
    let param = &new_params.params[index];
    // The edit is inside the parameter, no later than the line the body
    // opens on, and nothing outside the default value differs.
    if changed < param.first_line || changed > param.last_line || changed > new_params.body_line {
        return None;
    }
    let old_param = &old_params.params[index];
    let (edit, (new_start, new_end), (old_start, old_end)) =
        match (param.default_span, old_param.default_span) {
            (Some(new), Some(old)) => (DefaultEdit::Moved, new, old),
            // Between the name and the end of the parameter stand only its
            // type, `?` and the default. The first two are erased at run time.
            (Some(_), None) => (DefaultEdit::Added, param.tail_span, old_param.tail_span),
            (None, Some(_)) => (DefaultEdit::Removed, param.tail_span, old_param.tail_span),
            (None, None) => return None,
        };
    if new_source.get(..new_start)? != old_source.get(..old_start)?
        || new_source.get(new_end..)? != old_source.get(old_end..)?
    {
        return None;
    }
    let earlier_bindings_complete = new_params.params[..index].iter().all(|earlier| {
        binds_plain_identifier(&earlier.binding)
            && earlier
                .default
                .as_deref()
                .is_none_or(default_evaluation_completes)
    });
    Some(ChangedDefaultBinding {
        change: ChangedDefault {
            index,
            name: param.binding.clone(),
            edit,
            earlier_bindings_complete,
        },
        old_defaults: old_params
            .params
            .iter()
            .map(|param| param.default.clone())
            .collect(),
        new_defaults: new_params
            .params
            .iter()
            .map(|param| param.default.clone())
            .collect(),
        returned_expression: new_params.returned_expression,
    })
}

/// The owner's recorded source before and after the edit of its 0-based line
/// `changed`, whose whole file line is `new_line` and was `old_line`.
pub(super) fn owner_versions(
    owner_source: &str,
    changed: usize,
    new_line: &str,
    old_line: &str,
) -> Option<(String, String)> {
    if old_line.contains('\n') {
        return None;
    }
    let new_lines: Vec<&str> = owner_source.lines().collect();
    if changed >= new_lines.len() || new_lines[changed].trim() == old_line.trim() {
        return None;
    }
    // The recorded owner source starts at its declaration, so its first line
    // can be a suffix of the file line (`export ` dropped). For an arrow
    // function bound to a name it is the arrow alone, so a one-line
    // `export const wait = (s, ms = 500) => s + ms;` records
    // `(s, ms = 500) => s + ms` and the `;` goes too (#22131): cut the same
    // prefix and suffix from the old line.
    let old_line = if new_lines[changed] == new_line {
        old_line
    } else {
        let owner_line = new_lines[changed];
        let at = new_line.find(owner_line)?;
        if new_line[at + 1..].contains(owner_line) {
            return None;
        }
        let prefix = &new_line[..at];
        let suffix = &new_line[at + owner_line.len()..];
        old_line.strip_prefix(prefix)?.strip_suffix(suffix)?
    };
    let mut old_lines = new_lines.clone();
    old_lines[changed] = old_line;
    Some((old_lines.join("\n"), new_lines.join("\n")))
}

/// Whether a parameter as written (`a`, `a?: number`, `a: T`) binds one
/// plain identifier rather than a destructuring pattern.
fn binds_plain_identifier(binding: &str) -> bool {
    let name = binding
        .split([':', '?', '='])
        .next()
        .unwrap_or_default()
        .trim();
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_' || first == '$')
        && chars.all(|c| crate::analysis::is_name_letter(c) || c == '_' || c == '$')
}

/// Whether a call argument is definitely not `undefined`, so a default at
/// its position never applies: a number, string, boolean or `null` literal,
/// an object or array literal, a function, a `new` expression, or a template.
/// An identifier, a member, a call, `undefined`, `void`, a spread, or any
/// other expression may be `undefined`.
pub(crate) fn argument_is_definitely_defined(argument: &str) -> bool {
    let argument = strip_type_casts(argument.trim());
    if argument.is_empty() || argument.starts_with("...") {
        return false;
    }
    let masked = ts_mask_literals_and_comments(argument);
    // The mask blanks each character to one space; compare by character so
    // a non-ASCII literal (`{ level: 'é' }`) still reads (#15581 review).
    if masked.chars().count() != argument.chars().count() {
        return false;
    }
    let first = argument.chars().next();
    let closes = |open: char, close: char| {
        argument.starts_with(open)
            && argument.ends_with(close)
            && balanced_span(&masked, open, close) == Some(masked.len() - 1)
    };
    if closes('{', '}') || closes('[', ']') {
        return true;
    }
    if matches!(first, Some('\'' | '"' | '`')) {
        // One whole quoted or template literal.
        let quote = first.unwrap_or('"');
        return argument.len() >= 2
            && argument.ends_with(quote)
            && !argument[1..argument.len() - 1].contains(quote);
    }
    if matches!(argument, "true" | "false" | "null") {
        return true;
    }
    if argument.starts_with("new ") {
        return one_expression_is(argument, |expression| {
            matches!(expression, Expression::NewExpression(_))
        });
    }
    if (argument.starts_with("function") || argument.contains("=>"))
        && !argument.starts_with("function_")
    {
        return one_expression_is(argument, |expression| {
            matches!(
                expression,
                Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
            )
        });
    }
    let unsigned = argument.strip_prefix('-').unwrap_or(argument);
    numeric_literal_value(unsigned).is_some_and(|text| text.parse::<f64>().is_ok())
}

/// The expression under trailing TypeScript casts (`x as T`,
/// `x satisfies T`, `x!`), which do not change the runtime value. Only a
/// plain type name, dotted, with optional `[]`, is read as the cast type.
pub(super) fn strip_type_casts(argument: &str) -> &str {
    let mut argument = argument;
    loop {
        let before = argument;
        argument = argument.strip_suffix('!').unwrap_or(argument).trim_end();
        for keyword in [" as ", " satisfies "] {
            if let Some(at) = argument.rfind(keyword) {
                let cast = argument[at + keyword.len()..].trim();
                let plain = !cast.is_empty()
                    && cast.trim_end_matches("[]").chars().all(|c| {
                        crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '.')
                    });
                if plain {
                    argument = argument[..at].trim_end();
                }
            }
        }
        if argument == before {
            return argument;
        }
    }
}

/// The index of the bracket that closes the one at position 0, in masked
/// text where literals are blanked.
fn balanced_span(masked: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 0usize;
    for (at, c) in masked.char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(at);
            }
        }
    }
    None
}

/// #14817: whether evaluating `argument` before the call starts can be
/// read as completing, so an owner call that omits a later parameter does
/// run the owner. Only shapes whose evaluation cannot throw or run code
/// count: a literal, a plain identifier, a negated number, a function or
/// arrow value, and an array or object literal built only from those. A
/// call (`f(boom())`), member access, `new`, `await` or any other shape
/// refuses. An identifier read in its temporal dead zone is not modelled.
pub(crate) fn argument_evaluation_completes(argument: &str) -> bool {
    let argument = argument.trim();
    !argument.is_empty()
        && !argument.starts_with("...")
        && one_expression_is(argument, expression_evaluation_completes)
}

/// Whether an earlier parameter's default value evaluates without reading
/// any binding: the shapes `argument_evaluation_completes` accepts minus
/// identifiers, since `a = b` before `b`, `a = a` or an undeclared name
/// throws a ReferenceError before the changed default is read (#17056
/// review).
fn default_evaluation_completes(default: &str) -> bool {
    let default = default.trim();
    !default.is_empty()
        && one_expression_is(default, |expression| {
            evaluation_completes(expression, false)
        })
}

fn expression_evaluation_completes(expression: &Expression<'_>) -> bool {
    evaluation_completes(expression, true)
}

fn evaluation_completes(expression: &Expression<'_>, identifiers: bool) -> bool {
    use oxc_ast::ast::{ArrayExpressionElement, ObjectPropertyKind};
    use oxc_syntax::operator::UnaryOperator;
    match expression.get_inner_expression() {
        Expression::NumericLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::ArrowFunctionExpression(_)
        | Expression::FunctionExpression(_) => true,
        Expression::Identifier(_) => identifiers,
        Expression::TemplateLiteral(template) => template.expressions.is_empty(),
        Expression::UnaryExpression(unary) => {
            unary.operator == UnaryOperator::UnaryNegation
                && matches!(
                    unary.argument.get_inner_expression(),
                    Expression::NumericLiteral(_) | Expression::BigIntLiteral(_)
                )
        }
        Expression::ArrayExpression(array) => array.elements.iter().all(|element| match element {
            ArrayExpressionElement::SpreadElement(_) => false,
            ArrayExpressionElement::Elision(_) => true,
            other => other
                .as_expression()
                .is_some_and(|value| evaluation_completes(value, identifiers)),
        }),
        Expression::ObjectExpression(object) => {
            object.properties.iter().all(|property| match property {
                ObjectPropertyKind::ObjectProperty(property) => {
                    !property.computed && evaluation_completes(&property.value, identifiers)
                }
                ObjectPropertyKind::SpreadProperty(_) => false,
            })
        }
        _ => false,
    }
}

/// Whether the text parses as exactly one expression of the kind `accept`
/// names (a `new` expression, a function or an arrow), with nothing after it.
fn one_expression_is(argument: &str, accept: impl Fn(&Expression<'_>) -> bool) -> bool {
    let source = format!("({argument});");
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &source, SourceType::ts()).parse();
    if parsed.panicked || !parsed.errors.is_empty() || parsed.program.body.len() != 1 {
        return false;
    }
    let Statement::ExpressionStatement(statement) = &parsed.program.body[0] else {
        return false;
    };
    accept(statement.expression.get_inner_expression())
}

struct Param {
    binding: String,
    default: Option<String>,
    /// Byte span of the default value in the unwrapped source.
    default_span: Option<(usize, usize)>,
    /// Byte span from the end of the binding to the end of the parameter.
    tail_span: (usize, usize),
    first_line: usize,
    last_line: usize,
}

struct Signature {
    params: Vec<Param>,
    /// 0-based line where the owner's body opens.
    body_line: usize,
    /// See [`ChangedDefaultBinding::returned_expression`].
    returned_expression: Option<String>,
}

/// The owner's own parameter list, read from the first function or arrow in
/// the wrapped source. A rest parameter refuses: positions after it do not
/// exist, and its own position never holds a default.
fn signature(file: &Path, source: &str) -> Option<Signature> {
    for (prefix, suffix) in WRAPPERS {
        let wrapped = format!("{prefix}{source}{suffix}");
        let prefix_lines = prefix.matches('\n').count();
        let prefix_len = prefix.len();
        let found = parse_on_worker(file, &wrapped, move |file, text, allocator| {
            let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut reader = SignatureReader {
                text,
                found: None,
                refused: false,
            };
            oxc_ast_visit::Visit::visit_program(&mut reader, &parsed.program);
            if reader.refused {
                return None;
            }
            let signature = reader.found?;
            let unwrapped = |(start, end): (usize, usize)| {
                Some((start.checked_sub(prefix_len)?, end.checked_sub(prefix_len)?))
            };
            Some(Signature {
                params: signature
                    .params
                    .into_iter()
                    .map(|param| {
                        Some(Param {
                            default_span: param.default_span.and_then(unwrapped),
                            tail_span: unwrapped(param.tail_span)?,
                            first_line: param.first_line.saturating_sub(prefix_lines),
                            last_line: param.last_line.saturating_sub(prefix_lines),
                            ..param
                        })
                    })
                    .collect::<Option<Vec<_>>>()?,
                body_line: signature.body_line.saturating_sub(prefix_lines),
                returned_expression: signature.returned_expression,
            })
        })
        .ok()
        .flatten();
        if found.is_some() {
            return found;
        }
    }
    None
}

struct SignatureReader<'t> {
    text: &'t str,
    found: Option<Signature>,
    refused: bool,
}

impl SignatureReader<'_> {
    fn line_of(&self, offset: u32) -> usize {
        self.text
            .get(..offset as usize)
            .map_or(0, |head| head.matches('\n').count())
    }

    fn slice(&self, span: oxc_span::Span) -> Option<String> {
        self.text
            .get(span.start as usize..span.end as usize)
            .map(str::to_string)
    }

    /// The value a call returns when `body` is one `return` with nothing
    /// before or after it.
    fn returned(&self, body: &oxc_ast::ast::FunctionBody<'_>) -> Option<String> {
        if !body.directives.is_empty() {
            return None;
        }
        let [statement] = body.statements.as_slice() else {
            return None;
        };
        let Statement::ReturnStatement(statement) = statement else {
            return None;
        };
        self.slice(statement.argument.as_ref()?.span())
    }

    fn read(
        &mut self,
        params: &oxc_ast::ast::FormalParameters<'_>,
        body_start: u32,
        returned_expression: Option<String>,
    ) {
        if self.found.is_some() || self.refused {
            return;
        }
        if params.rest.is_some() {
            self.refused = true;
            return;
        }
        let mut read = Vec::new();
        for item in &params.items {
            let (Some(binding), default) = (
                self.slice(item.pattern.span()),
                item.initializer
                    .as_ref()
                    .map(|initializer| self.slice(initializer.span())),
            ) else {
                self.refused = true;
                return;
            };
            let default = match default {
                Some(Some(text)) => Some(text),
                Some(None) => {
                    self.refused = true;
                    return;
                }
                None => None,
            };
            read.push(Param {
                binding,
                default,
                default_span: item.initializer.as_ref().map(|initializer| {
                    let span = initializer.span();
                    (span.start as usize, span.end as usize)
                }),
                tail_span: (item.pattern.span().end as usize, item.span.end as usize),
                first_line: self.line_of(item.span.start),
                last_line: self.line_of(item.span.end.saturating_sub(1)),
            });
        }
        self.found = Some(Signature {
            params: read,
            body_line: self.line_of(body_start),
            returned_expression,
        });
    }
}

impl<'a> oxc_ast_visit::Visit<'a> for SignatureReader<'_> {
    fn enter_node(&mut self, kind: oxc_ast::ast_kind::AstKind<'a>) {
        use oxc_ast::ast_kind::AstKind;
        match kind {
            AstKind::Function(function) => match &function.body {
                Some(body) => {
                    let returned = (!function.r#async && !function.generator)
                        .then(|| self.returned(body))
                        .flatten();
                    self.read(&function.params, body.span.start, returned);
                }
                None => self.refused |= self.found.is_none(),
            },
            AstKind::ArrowFunctionExpression(arrow) => {
                let returned = match arrow.body.statements.first() {
                    _ if arrow.r#async => None,
                    Some(Statement::ExpressionStatement(value)) if arrow.expression => {
                        self.slice(value.expression.span())
                    }
                    _ => self.returned(&arrow.body),
                };
                self.read(&arrow.params, arrow.body.span.start, returned);
            }
            _ => {}
        }
    }
}
