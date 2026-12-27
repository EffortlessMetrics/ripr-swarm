//! Builder override: a test that overwrites a changed field before reading it
//! (RIPR-SPEC-0040 builder override, #6613).
//!
//! A `return_value` probe on a struct literal (`RetryBuilder { attempts: 4,
//! delay_ms: 100 }`) or a `field_construction` probe on one of its fields
//! (`attempts: 4`) is confirmed by `reveal` when an assertion names one of the
//! changed tokens, typically a field read (`retry.attempts`). When the test
//! sets that same field on the owner's result before reading it
//! (`RetryBuilder::new().attempts(5).build()`), the changed initializer never
//! reaches the assertion: the read observes the test's own value, and the
//! shared field name is coincidence, not observation.
//!
//! Everything here is read from the syntax tree, and every decision fails
//! closed toward the existing credit: a field counts as overridden only when
//! the assertion is the one macro call on its `OracleFact` line, every mention
//! of the field in it is a field read, and each read's value is tied to the
//! owner call through its own method-call receiver chain or through `let`
//! bindings, with a setter whose result flows into the read value: a
//! setter-shaped call (`.field(arg)`, `.with_field(arg)`, `.set_field(arg)`)
//! on that receiver chain whose indexed body plainly stores its argument in
//! the field ([`setter_plainly_writes`]; a name alone proves nothing, since
//! `with_attempts(n)` may add or clamp), a reassignment `b = b.field(arg)`, or a field
//! assignment `b.field = value` after the binding's `let`. Setter calls inside
//! arguments, a setter whose result is discarded (`b.with_field(5);`), a
//! non-setter chained after the setter
//! (`RetryBuilder::new().attempts(5).reset().build()`), and
//! anything the tree cannot tie to the owner leave the token confirming, and
//! so does any other later statement that touches the binding
//! (`b.reset();`, `if c { b = .. }`, `let r = &mut b;`). The conventional
//! zero-argument `.build()` terminal is the copy-through conversion to the
//! owner's result and does not by itself withhold override credit.

use crate::analysis::syntax::{parse_clean_source_file, ra::LineIndex};
use ra_ap_syntax::{
    AstNode, SourceFile, SyntaxKind, SyntaxNode, TextSize,
    ast::{self, HasArgList, HasAttrs, HasGenericArgs, HasGenericParams, HasName},
};
use std::{cell::RefCell, collections::BTreeMap, path::PathBuf, rc::Rc};

use super::super::rust_index::{OracleFact, RustIndex, TestSummary};

mod mutation;

/// Upper bound on `let` hops from the assertion's receiver back to the owner
/// call (`retry` <- `builder.build()` <- `RetryBuilder::new()`).
const MAX_BINDING_HOPS: usize = 4;

/// The owner call a test value must come from: the owner's bare name and,
/// for an associated function, the type it is defined on
/// (`src/settings.rs::impl RetryBuilder::new` -> `RetryBuilder`, `new`).
#[derive(Clone, Copy, Debug)]
pub(super) struct OwnerCall<'a> {
    name: &'a str,
    impl_type: Option<&'a str>,
    /// Method names on the owner's type verified to store their argument in
    /// an overridden field ([`setter_plainly_writes`]). Empty until
    /// [`OwnerCall::with_setters`]: no method call then counts as a setter.
    setters: &'a [String],
}

impl<'a> OwnerCall<'a> {
    /// Reads the owner call from the owner symbol id. `None` when the id has
    /// no bare name.
    pub(super) fn from_symbol(symbol: &'a str) -> Option<Self> {
        let mut segments = symbol.rsplit("::");
        let name = segments.next().filter(|name| is_identifier(name))?;
        let impl_type = segments
            .next()
            .and_then(|segment| segment.strip_prefix("impl "))
            .map(|ty| {
                // `impl Trait for Type` names the type last; generics are
                // dropped from the type name.
                let ty = ty.rsplit(" for ").next().unwrap_or(ty).trim();
                ty.split('<').next().unwrap_or(ty).trim()
            });
        Some(Self {
            name,
            impl_type,
            setters: &[],
        })
    }

    /// The owner's bare name (`ship` for `impl Inventory::ship`).
    pub(super) fn name(&self) -> &'a str {
        self.name
    }

    /// The owner type, when the owner is an associated function.
    pub(super) fn impl_type(&self) -> Option<&'a str> {
        self.impl_type
    }

    /// The same owner with its verified setter method names.
    pub(super) fn with_setters(self, setters: &'a [String]) -> Self {
        Self { setters, ..self }
    }

    /// Whether `call` is a direct call of the owner: `RetryBuilder::new(..)`
    /// or `Self::new(..)` for an associated owner, a bare `owner(..)` for a
    /// free one.
    fn is_called_by(&self, call: &ast::CallExpr) -> bool {
        let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
            return false;
        };
        let Some(path) = callee.path() else {
            return false;
        };
        let named = path
            .segment()
            .and_then(|segment| segment.name_ref())
            .is_some_and(|name| name.text() == self.name);
        if !named {
            return false;
        }
        let qualifier = path
            .qualifier()
            .and_then(|qualifier| qualifier.segment())
            .map(|segment| {
                segment
                    .name_ref()
                    .map(|name| name.text().to_string())
                    .unwrap_or_else(|| segment.syntax().text().to_string())
            });
        match (self.impl_type, qualifier.as_deref()) {
            (Some(ty), Some(qualifier)) => qualifier == ty || qualifier == "Self",
            (None, None) => true,
            _ => false,
        }
    }
}

/// Field names a struct-literal expression initializes, read from its
/// `RecordExpr` (`RetryBuilder { attempts: 4, delay_ms: 100 }` ->
/// `["attempts", "delay_ms"]`). Shorthand initializers count; a `..base`
/// spread does not. Empty for anything that is not one struct literal.
pub(super) fn struct_literal_fields(expression: &str) -> Vec<String> {
    struct_literal_initializers(expression)
        .fields
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

/// The `(field, initializer text)` pairs of a struct literal, in source order.
pub(super) fn struct_literal_field_texts(expression: &str) -> Vec<(String, String)> {
    struct_literal_initializers(expression).fields
}

/// A struct literal read from its `RecordExpr`.
#[derive(Default)]
struct StructLiteral {
    /// The literal's type or enum-variant path (`Request`, `E::Old`).
    path: String,
    /// `(field, initializer text)` pairs in source order; a shorthand
    /// initializer's text is the field name.
    fields: Vec<(String, String)>,
    /// Whether a `..base` spread follows.
    spread: bool,
}

/// Reads one struct literal. Empty for anything that is not one.
fn struct_literal_initializers(expression: &str) -> StructLiteral {
    let source = format!(
        "fn __ripr_struct_literal() {{ let _ = {}; }}",
        expression.trim().trim_end_matches(';')
    );
    let Some(parse) = parse_clean_source_file(&source) else {
        return StructLiteral::default();
    };
    let Some(ast::Expr::RecordExpr(record)) = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)
        .and_then(|statement| statement.initializer())
    else {
        return StructLiteral::default();
    };
    let Some(list) = record.record_expr_field_list() else {
        return StructLiteral::default();
    };
    let fields = list
        .fields()
        .filter_map(|field| {
            let name = field.field_name()?.text().to_string();
            let text = field
                .expr()
                .map_or_else(|| name.clone(), |expr| expr.syntax().text().to_string());
            Some((name, text))
        })
        .collect();
    StructLiteral {
        path: record
            .path()
            .map(|path| normalized(&path.syntax().text().to_string()))
            .unwrap_or_default(),
        fields,
        spread: list.spread().is_some(),
    }
}

/// The fields whose initializer differs between a struct literal's `before`
/// and `after` text, when both are one struct literal over the same field
/// names, neither has a `..base` spread, and the change touches a proper,
/// non-empty subset of them (`Request { url, timeout_ms: t.unwrap_or(30_000) }`
/// -> `Request { url, timeout_ms: t.unwrap_or(3_000) }` names `timeout_ms`
/// alone). `None` otherwise, so a caller keeps every field in play.
pub(super) fn changed_struct_literal_fields(before: &str, after: &str) -> Option<Vec<String>> {
    let changed = changed_struct_literal_field_names(before, after)?;
    (changed.len() < struct_literal_initializers(after).fields.len()).then_some(changed)
}

fn changed_struct_literal_field_names(before: &str, after: &str) -> Option<Vec<String>> {
    let (before, after) = (
        struct_literal_initializers(before),
        struct_literal_initializers(after),
    );
    if after.fields.is_empty()
        || before.spread
        || after.spread
        || before.path != after.path
        || before.fields.len() != after.fields.len()
        || before
            .fields
            .iter()
            .zip(&after.fields)
            .any(|(b, a)| b.0 != a.0)
    {
        return None;
    }
    let changed: Vec<String> = before
        .fields
        .iter()
        .zip(&after.fields)
        .filter(|(b, a)| normalized(&b.1) != normalized(&a.1))
        .map(|(_, a)| a.0.clone())
        .collect();
    (!changed.is_empty()).then_some(changed)
}

/// The initializer's non-trivia tokens joined by one space, so formatting and
/// comments never count as a change while whitespace inside a string or char
/// literal (one token) still does. Text that does not parse compares as itself.
fn normalized(text: &str) -> String {
    let source = format!("fn __ripr_initializer() {{ let _ = {text}; }}");
    let Some(parse) = parse_clean_source_file(&source) else {
        return text.to_string();
    };
    let Some(expr) = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)
        .and_then(|statement| statement.initializer())
    else {
        return text.to_string();
    };
    expr.syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !matches!(token.kind(), SyntaxKind::WHITESPACE | SyntaxKind::COMMENT))
        .map(|token| token.text().to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parser-backed read of one test body for [`overridden_fields_read`]: tree
/// and a line index built once per matching body text per worker thread.
struct TestBodySyntax {
    tree: SourceFile,
    lines: LineIndex,
}

/// Stable test identity within one index; body bytes are checked separately.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct TestBodyIdentity {
    file: PathBuf,
    start_line: usize,
    name: String,
}

struct TestBodyCacheSlot {
    body_len: usize,
    body_hash: u64,
    syntax: Option<Rc<TestBodySyntax>>,
}

/// Thread-local cache of parsed test bodies for [`overridden_fields_read`].
/// Each slot stores the body length and hash observed at parse time; a hit on
/// `(file, start_line, name)` with a different body re-parses so a long-lived
/// worker does not keep an edited test's old tree. When the map is full, it
/// clears before inserting a new identity (same bound as the small-text parse
/// memo in `syntax::nesting`).
fn overridden_test_body_cache_capacity() -> usize {
    if cfg!(test) { 4 } else { 512 }
}

fn body_fingerprint(body: &str) -> (usize, u64) {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    body.hash(&mut hasher);
    (body.len(), hasher.finish())
}

thread_local! {
    static OVERRIDDEN_TEST_BODY: RefCell<BTreeMap<TestBodyIdentity, TestBodyCacheSlot>> =
        const { RefCell::new(BTreeMap::new()) };
}

#[cfg(test)]
thread_local! {
    static OVERRIDDEN_TEST_BODY_PARSE_COUNT: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// Calls to [`parse_clean_source_file`] for a test body inside
/// [`overridden_fields_read`]'s per-test cache on this thread.
#[cfg(test)]
pub(super) fn overridden_test_body_parse_count() -> usize {
    OVERRIDDEN_TEST_BODY_PARSE_COUNT.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(super) fn overridden_test_body_cache_len() -> usize {
    OVERRIDDEN_TEST_BODY.with(|cache| cache.borrow().len())
}

#[cfg(test)]
pub(super) fn clear_overridden_test_body_cache() {
    OVERRIDDEN_TEST_BODY.with(|cache| cache.borrow_mut().clear());
}

fn parse_test_body_syntax(body: &str) -> Option<Rc<TestBodySyntax>> {
    #[cfg(test)]
    OVERRIDDEN_TEST_BODY_PARSE_COUNT.with(|count| count.set(count.get() + 1));
    parse_clean_source_file(body).map(|parse| {
        Rc::new(TestBodySyntax {
            tree: parse.tree(),
            lines: LineIndex::new(body),
        })
    })
}

fn cached_test_body_syntax(test: &TestSummary) -> Option<Rc<TestBodySyntax>> {
    let identity = TestBodyIdentity {
        file: test.file.clone(),
        start_line: test.start_line,
        name: test.name.clone(),
    };
    let body = test.body.as_str();
    let fingerprint = body_fingerprint(body);
    OVERRIDDEN_TEST_BODY.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(slot) = cache.get(&identity)
            && slot.body_len == fingerprint.0
            && slot.body_hash == fingerprint.1
        {
            return slot.syntax.clone();
        }
        let syntax = parse_test_body_syntax(body);
        let capacity = overridden_test_body_cache_capacity();
        if cache.len() >= capacity && !cache.contains_key(&identity) {
            cache.clear();
        }
        cache.insert(
            identity,
            TestBodyCacheSlot {
                body_len: fingerprint.0,
                body_hash: fingerprint.1,
                syntax: syntax.clone(),
            },
        );
        syntax
    })
}

/// The subset of `fields` whose every mention in `assertion` is a field read
/// on a value the test overwrote that field on after obtaining it from the
/// `owner` call. Empty when the assertion cannot be located by its line in
/// `test`'s body, or when anything along the way cannot be read.
pub(super) fn overridden_fields_read(
    test: &TestSummary,
    assertion: &OracleFact,
    owner: OwnerCall<'_>,
    fields: &[String],
) -> Vec<String> {
    if fields.is_empty() {
        return Vec::new();
    }
    let Some(cached) = cached_test_body_syntax(test) else {
        return Vec::new();
    };
    let Some(assertion_call) =
        assertion_macro_at_line(&cached.tree, &cached.lines, test, assertion)
    else {
        return Vec::new();
    };
    let Some(arguments) = assertion_call.token_tree() else {
        return Vec::new();
    };
    let fragment_source = format!(
        "fn __ripr_assertion_arguments() {{ let _ = {}; }}",
        arguments.syntax().text()
    );
    let Some(fragment) = parse_clean_source_file(&fragment_source) else {
        return Vec::new();
    };
    let visible = visible_statements_before(assertion_call.syntax());
    fields
        .iter()
        .filter(|field| every_mention_is_overridden_read(&fragment.tree(), &visible, owner, field))
        .cloned()
        .collect()
}

/// Affirmative origin for a literal-pinned field read. Unlike override refusal,
/// this requires every receiver transformation to be proved field-preserving.
pub(in crate::analysis) fn owner_field_read_identity(
    probe: &crate::domain::Probe,
    index: &RustIndex,
    test: &TestSummary,
    assertion: &OracleFact,
    syntax: &super::OwnerPinSyntax,
    expansion: &super::implicit_effect::ImplicitExpansionContext<'_>,
) -> bool {
    mutation::field_read_identity(probe, index, test, assertion, syntax, expansion)
        || field_identity(probe, index, test, assertion, syntax, expansion).is_some()
}
/// The value-evaluating mutation identity alone, without the literal-pinned
/// field fallback. A changed `self.<field> = ..` assignment keeps the
/// RIPR-SPEC-0228 exact-read rule as its literal authority (#14407).
pub(in crate::analysis) fn owner_field_mutation_identity(
    probe: &crate::domain::Probe,
    index: &RustIndex,
    test: &TestSummary,
    assertion: &OracleFact,
    syntax: &super::OwnerPinSyntax,
    expansion: &super::implicit_effect::ImplicitExpansionContext<'_>,
) -> bool {
    mutation::field_read_identity(probe, index, test, assertion, syntax, expansion)
}
fn field_identity(
    probe: &crate::domain::Probe,
    index: &RustIndex,
    test: &TestSummary,
    assertion: &OracleFact,
    syntax: &super::OwnerPinSyntax,
    expansion: &super::implicit_effect::ImplicitExpansionContext<'_>,
) -> Option<()> {
    use crate::domain::ProbeFamily;
    let owner_id = probe.owner.as_ref()?;
    let function = index
        .functions()
        .iter()
        .find(|function| function.id == *owner_id)?;
    let owner = OwnerCall::from_symbol(&owner_id.0)?;
    let fields = match probe.family {
        ProbeFamily::FieldConstruction => {
            vec![super::reveal::constructed_field_name(&probe.expression)?.to_string()]
        }
        ProbeFamily::ReturnValue if probe.expression.contains('{') => match probe.before.as_deref()
        {
            Some(before) => changed_struct_literal_field_names(before, &probe.expression)?,
            None => struct_literal_fields(&probe.expression),
        },
        _ => return None,
    };
    let tree = parse_clean_source_file(&test.body)?.tree();
    let lines = LineIndex::new(&test.body);
    let call = assertion_macro_at_line(&tree, &lines, test, assertion)?;
    let visible = visible_statements_before(call.syntax());
    let operands = super::reveal::assertion_comparison_operands(&assertion.text)?;
    for (subject, expected) in [(operands[0], operands[1]), (operands[1], operands[0])] {
        let subject = parsed_operand(subject)?;
        let expected = parsed_operand(expected)?;
        if !matches!(expected, ast::Expr::Literal(_)) {
            continue;
        }
        let (field, receiver) = match subject {
            ast::Expr::FieldExpr(read) => (read.name_ref()?.text().to_string(), read.expr()?),
            ast::Expr::MethodCallExpr(read) => {
                if read.generic_arg_list().is_some()
                    || read
                        .arg_list()
                        .is_none_or(|args| args.args().next().is_some())
                {
                    continue;
                }
                let field = primitive_getter_field(
                    function,
                    owner.impl_type?,
                    read.name_ref()?.text(),
                    &fields,
                    index,
                    syntax,
                    expansion,
                )?;
                (field, read.receiver()?)
            }
            _ => continue,
        };
        if fields.contains(&field)
            && field_origin(
                &receiver,
                &visible,
                &field,
                MAX_BINDING_HOPS,
                &FieldOrigin {
                    owner,
                    function,
                    index,
                    test,
                    syntax,
                },
            )
        {
            return Some(());
        }
    }
    None
}
/// The unique inherent getter body whose dispatch is closed over the current
/// indexed expansion/import/trait surface. Body shape and field/type contracts
/// remain the consumer's job; a matching inherent body alone is not dispatch.
pub(in crate::analysis) fn getter_dispatch_body<'a>(
    index: &'a RustIndex,
    ty: &str,
    name: &str,
    expansion: &super::implicit_effect::ImplicitExpansionContext<'_>,
) -> Option<(&'a super::super::rust_index::FunctionSummary, &'a str)> {
    if !expansion.admits_getter_dispatch(ty) {
        return None;
    }
    indexed_getter_body(index, ty, name)
}

/// Indexed source view only. This rejects known competing definitions but
/// grants no closed-dispatch authority in the presence of unknown expansion.
pub(in crate::analysis) fn indexed_getter_body<'a>(
    index: &'a RustIndex,
    ty: &str,
    name: &str,
) -> Option<(&'a super::super::rust_index::FunctionSummary, &'a str)> {
    indexed_getter_body_with_nominal_scope(index, ty, name, false)
}

/// Keyed getters retain complete dispatch closure, while a method on a
/// separately established nominal receiver cannot intercept this receiver.
/// This does not relax the primitive-getter or RefCell observer contracts.
pub(in crate::analysis) fn keyed_getter_dispatch_body<'a>(
    index: &'a RustIndex,
    ty: &str,
    name: &str,
    expansion: &super::implicit_effect::ImplicitExpansionContext<'_>,
) -> Option<(&'a super::super::rust_index::FunctionSummary, &'a str)> {
    if !expansion.admits_getter_dispatch(ty) {
        return None;
    }
    indexed_getter_body_with_nominal_scope(index, ty, name, true)
}

fn indexed_getter_body_with_nominal_scope<'a>(
    index: &'a RustIndex,
    ty: &str,
    name: &str,
    distinct_nominal_receivers: bool,
) -> Option<(&'a super::super::rust_index::FunctionSummary, &'a str)> {
    let body = inherent_method_body(index, ty, name)?;
    let getter = index.functions().iter().find(|candidate| {
        candidate.name == name
            && candidate.body.as_str() == body
            && matches!(&candidate.item.container,
                crate::analysis::facts::FunctionContainer::Inherent { self_ty } if self_ty == ty)
    })?;
    if !getter.attrs.is_empty()
        || !getter.impl_attrs.is_empty()
        || !(if distinct_nominal_receivers {
            super::owner_pin::keyed_getter_dispatch_is_unambiguous(getter, index)
        } else {
            super::owner_pin::getter_dispatch_is_unambiguous(getter, index)
        })
    {
        return None;
    }
    Some((getter, body))
}

/// The existing getter/body and primitive-field authorities establish the
/// observed slot. Dispatch closure excludes trait interception before the
/// ordinary field-origin walker proves instance identity and currentness.
fn primitive_getter_field(
    owner: &super::super::rust_index::FunctionSummary,
    ty: &str,
    name: &str,
    fields: &[String],
    index: &RustIndex,
    syntax: &super::OwnerPinSyntax,
    expansion: &super::implicit_effect::ImplicitExpansionContext<'_>,
) -> Option<String> {
    let (getter, body) = getter_dispatch_body(index, ty, name, expansion)?;
    // Preserve the primitive observer's same-file owner contract.
    if getter.file != owner.file {
        return None;
    }
    let parsed = parse_clean_source_file(body)?;
    let function = parsed.tree().syntax().children().find_map(ast::Fn::cast)?;
    let tail = function.body()?.stmt_list()?.tail_expr()?;
    let ast::Expr::FieldExpr(read) = tail else {
        return None;
    };
    let ast::Expr::PathExpr(receiver) = read.expr()? else {
        return None;
    };
    if single_identifier(&receiver).as_deref() != Some("self") {
        return None;
    }
    let field = read.name_ref()?.text().to_string();
    (fields.contains(&field)
        && super::owner_pin::indexed_owner_field_builtin_integer(owner, ty, &field, index, syntax)
            .is_some()
        && getter_plainly_reads(index, ty, name, &field))
    .then_some(field)
}

fn parsed_operand(text: &str) -> Option<ast::Expr> {
    let tree = parse_clean_source_file(&format!("fn operand() {{ {text}; }}"))?.tree();
    let function = tree.syntax().children().find_map(ast::Fn::cast)?;
    let statements: Vec<_> = function.body()?.stmt_list()?.statements().collect();
    let [ast::Stmt::ExprStmt(statement)] = statements.as_slice() else {
        return None;
    };
    statement.expr()
}
struct FieldOrigin<'a> {
    owner: OwnerCall<'a>,
    function: &'a super::super::rust_index::FunctionSummary,
    index: &'a RustIndex,
    test: &'a TestSummary,
    syntax: &'a super::OwnerPinSyntax,
}

fn field_origin(
    expression: &ast::Expr,
    visible: &[ast::Stmt],
    field: &str,
    hops: usize,
    context: &FieldOrigin<'_>,
) -> bool {
    let FieldOrigin {
        owner,
        function,
        index,
        test,
        syntax,
    } = context;
    if hops == 0 {
        return false;
    }
    let mut root = expression.clone();
    loop {
        let next = match &root {
            ast::Expr::ParenExpr(paren) => paren.expr(),
            ast::Expr::MethodCallExpr(call) => {
                let preserves = owner.impl_type.is_some_and(|ty| {
                    call.name_ref().is_some_and(|name| {
                        super::effect_carrier::EffectStateCarrier::method_preserves_field(
                            index,
                            ty,
                            name.text(),
                            field,
                        )
                    })
                });
                if !preserves {
                    return false;
                }
                call.receiver()
            }
            _ => break,
        };
        let Some(next) = next else { return false };
        root = next;
    }
    match &root {
        ast::Expr::CallExpr(call) => {
            let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
                return false;
            };
            let names_owner = callee
                .path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .is_some_and(|name| name.text() == function.name);
            names_owner
                && super::OwnerReturnPin::field_call_binds_owner(
                    function,
                    index,
                    test,
                    &call.syntax().text().to_string(),
                    syntax,
                )
        }
        ast::Expr::PathExpr(path) => {
            let Some(binding) = single_identifier(path) else {
                return false;
            };
            let Some((at, definition)) = binding_let(visible, &binding) else {
                return false;
            };
            let Some(initializer) = definition.initializer() else {
                return false;
            };
            if !field_origin(
                &initializer,
                &visible_statements_before(definition.syntax()),
                field,
                hops - 1,
                context,
            ) {
                return false;
            }
            visible[at + 1..].iter().all(|statement| {
                if !mentions_identifier(statement.syntax(), &binding) {
                    return true;
                }
                // A let initializer can also assign or call a mutating method.
                // Only a direct alias or field read is an inert intervening read.
                if let ast::Stmt::LetStmt(statement) = statement {
                    return statement
                        .initializer()
                        .is_some_and(|expression| plain_binding_read(expression, &binding));
                }
                let ast::Stmt::ExprStmt(statement) = statement else {
                    return false;
                };
                let Some(ast::Expr::MethodCallExpr(call)) = statement.expr() else {
                    return false;
                };
                let Some(ast::Expr::PathExpr(receiver)) = call.receiver() else {
                    return false;
                };
                if single_identifier(&receiver).as_deref() != Some(binding.as_str()) {
                    return false;
                }
                owner.impl_type.is_some_and(|ty| {
                    call.name_ref().is_some_and(|name| {
                        discarded_method_keeps_scalar(index, ty, name.text(), field)
                    })
                })
            })
        }
        _ => false,
    }
}
fn plain_binding_read(mut expression: ast::Expr, binding: &str) -> bool {
    loop {
        let next = match expression {
            ast::Expr::PathExpr(path) => {
                return single_identifier(&path).as_deref() == Some(binding);
            }
            ast::Expr::ParenExpr(paren) => paren.expr(),
            ast::Expr::FieldExpr(field) => field.expr(),
            _ => return false,
        };
        let Some(next) = next else { return false };
        expression = next;
    }
}

fn discarded_method_keeps_scalar(index: &RustIndex, ty: &str, name: &str, field: &str) -> bool {
    let Some(definition) = declared_once(index, ty) else {
        return false;
    };
    let Some(ast::FieldList::RecordFieldList(fields)) = definition.field_list() else {
        return false;
    };
    let scalar = fields.fields().any(|entry| {
        entry.name().is_some_and(|name| name.text() == field)
            && entry.ty().is_some_and(|ty| {
                matches!(
                    ty.syntax().text().to_string().as_str(),
                    "bool"
                        | "char"
                        | "u8"
                        | "u16"
                        | "u32"
                        | "u64"
                        | "u128"
                        | "usize"
                        | "i8"
                        | "i16"
                        | "i32"
                        | "i64"
                        | "i128"
                        | "isize"
                        | "f32"
                        | "f64"
                )
            })
    });
    if !scalar {
        return false;
    }
    let Some(source) = inherent_method_body(index, ty, name) else {
        return false;
    };
    let Some(tree) = parse_clean_source_file(source).map(|parse| parse.tree()) else {
        return false;
    };
    tree.syntax()
        .children()
        .find_map(ast::Fn::cast)
        .and_then(|method| method.param_list())
        .and_then(|parameters| parameters.self_param())
        .is_some_and(|receiver| receiver.amp_token().is_some() && receiver.mut_token().is_none())
}

/// The single macro call (`assert_eq!(..)`) starting on the assertion's line.
/// Two calls on the line, or none, leave the assertion unlocated.
pub(super) fn assertion_macro_at_line(
    tree: &SourceFile,
    lines: &LineIndex,
    test: &TestSummary,
    assertion: &OracleFact,
) -> Option<ast::MacroCall> {
    let relative_line = assertion.line.checked_sub(test.start_line)?;
    let mut calls = tree
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|call| {
            let start = macro_name_start(call);
            lines.line(start).saturating_sub(1) == relative_line
        });
    let call = calls.next()?;
    calls.next().is_none().then_some(call)
}

/// The macro call's own start, at its path (an attributed call spans its
/// attributes).
fn macro_name_start(call: &ast::MacroCall) -> TextSize {
    call.path()
        .map(|path| path.syntax().text_range().start())
        .unwrap_or_else(|| call.syntax().text_range().start())
}

fn every_mention_is_overridden_read(
    fragment: &SourceFile,
    visible: &[ast::Stmt],
    owner: OwnerCall<'_>,
    field: &str,
) -> bool {
    let mentions: Vec<_> = fragment
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT && token.text() == field)
        .collect();
    !mentions.is_empty()
        && mentions.iter().all(|token| {
            let Some(read) = token
                .parent()
                .and_then(ast::NameRef::cast)
                .and_then(|name| name.syntax().parent())
                .and_then(ast::FieldExpr::cast)
            else {
                return false;
            };
            read.expr().is_some_and(|receiver| {
                value_state(&receiver, visible, owner, field, MAX_BINDING_HOPS)
                    == ValueState::Overridden
            })
        })
}

/// What a test value carries in `field` relative to the owner's result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ValueState {
    /// The value comes from the owner call and the test wrote `field` on it.
    Overridden,
    /// The value comes from the owner call and `field` was not written.
    Default,
    /// The value could not be tied to the owner call.
    Unknown,
}

/// Whether a setter of `field` is on the receiver chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChainWrite {
    /// A verified setter of `field` is on the chain, and no later
    /// non-terminal method sits outside it.
    Setter,
    /// No setter of `field` is on the chain.
    None,
    /// A non-setter method sits after a setter, so override credit is
    /// withheld (fail closed: no gap).
    Unknown,
}

/// Follows `expression`'s method-call receiver chain back to the owner call,
/// directly or through `let` bindings among `visible` (the statements that
/// run before it, nearest last). Only receivers are followed: a setter inside
/// an argument writes some other value.
fn value_state(
    expression: &ast::Expr,
    visible: &[ast::Stmt],
    owner: OwnerCall<'_>,
    field: &str,
    hops: usize,
) -> ValueState {
    let (root, chain) = chain_root(expression, owner, field);
    if matches!(chain, ChainWrite::Unknown) {
        return ValueState::Unknown;
    }
    let setter_on_chain = matches!(chain, ChainWrite::Setter);
    let combine = |state: ValueState, written: bool| match state {
        ValueState::Unknown => ValueState::Unknown,
        _ if written => ValueState::Overridden,
        state => state,
    };
    match root {
        ast::Expr::CallExpr(call) if owner.is_called_by(&call) => {
            combine(ValueState::Default, setter_on_chain)
        }
        ast::Expr::PathExpr(path) => {
            let Some(binding) = single_identifier(&path) else {
                return ValueState::Unknown;
            };
            let Some(hops) = hops.checked_sub(1) else {
                return ValueState::Unknown;
            };
            let Some((index, statement)) = binding_let(visible, &binding) else {
                return ValueState::Unknown;
            };
            let Some(initializer) = statement.initializer() else {
                return ValueState::Unknown;
            };
            let bound = value_state(
                &initializer,
                &visible_statements_before(statement.syntax()),
                owner,
                field,
                hops,
            );
            match binding_writes(&visible[index + 1..], &binding, owner, field) {
                None => ValueState::Unknown,
                Some(written) => combine(bound, setter_on_chain || written),
            }
        }
        _ => ValueState::Unknown,
    }
}

/// The root of `expression`'s receiver chain (through method calls, parens
/// and `?`), and whether a setter of `field` is on the chain. Walking from
/// the outermost call inward, a non-setter other than the copy-through
/// terminal that is seen before the setter is found sits *after* that setter
/// in source order and makes the chain [`ChainWrite::Unknown`].
fn chain_root(
    expression: &ast::Expr,
    owner: OwnerCall<'_>,
    field: &str,
) -> (ast::Expr, ChainWrite) {
    let mut current = expression.clone();
    let mut setter = false;
    let mut later_non_terminal = false;
    loop {
        let next = match &current {
            ast::Expr::MethodCallExpr(call) => {
                if is_setter(call, owner, field) {
                    setter = true;
                } else if !is_copy_through_terminal(call) && !setter {
                    later_non_terminal = true;
                }
                call.receiver()
            }
            ast::Expr::ParenExpr(paren) => paren.expr(),
            ast::Expr::TryExpr(try_expr) => try_expr.expr(),
            _ => None,
        };
        match next {
            Some(next) => current = next,
            None => {
                let write = if later_non_terminal && setter {
                    ChainWrite::Unknown
                } else if setter {
                    ChainWrite::Setter
                } else {
                    ChainWrite::None
                };
                return (current, write);
            }
        }
    }
}

/// The conventional builder terminal whose body copies fields onto the
/// owner's result (`RetryBuilder::new().attempts(5).build()`). It is not a
/// setter of `field`, but it also does not sit *after* the setter as a
/// later mutation: it is the conversion that produces the value being read.
/// A zero-argument `.build()` is recognized here from the call site; other
/// names fail closed as unknown later methods. Indexed-body proof of that
/// copy lives with setter verification and is not required to exempt this
/// one terminal spelling.
fn is_copy_through_terminal(call: &ast::MethodCallExpr) -> bool {
    call.name_ref().is_some_and(|name| name.text() == "build")
        && call
            .arg_list()
            .is_some_and(|arguments| arguments.args().next().is_none())
}

/// The setter-shaped method names for `field`: `field`, `with_field`,
/// `set_field`.
pub(super) fn setter_names(field: &str) -> [String; 3] {
    [
        field.to_string(),
        format!("with_{field}"),
        format!("set_{field}"),
    ]
}

/// Whether `name` is one of `field`'s setter-shaped names: `field`,
/// `with_field`, or `set_field`.
///
/// Allocation-free counterpart to [`setter_names`], which builds three owned
/// `String`s for the same set. The two agree exactly: `strip_prefix` yields
/// `Some(field)` only for the name `prefix + field`, so each arm reconstructs
/// exactly one member of `{field, "with_" + field, "set_" + field}`.
fn is_setter_name(name: &str, field: &str) -> bool {
    name == field
        || name.strip_prefix("with_") == Some(field)
        || name.strip_prefix("set_") == Some(field)
}

/// A setter-shaped call writing `field` with an argument (`.field(5)`,
/// `.with_field(5)`, `.set_field(5)`) whose method the owner verified. A
/// zero-argument `.field()` reads.
fn is_setter(call: &ast::MethodCallExpr, owner: OwnerCall<'_>, field: &str) -> bool {
    let named = call.name_ref().is_some_and(|name| {
        let name = name.text();
        is_setter_name(name, field) && owner.setters.iter().any(|setter| setter == name)
    });
    named
        && call
            .arg_list()
            .is_some_and(|arguments| arguments.args().next().is_some())
}

fn single_identifier(path: &ast::PathExpr) -> Option<String> {
    let path = path.path()?;
    if path.qualifier().is_some() {
        return None;
    }
    let name = path.segment()?.name_ref()?.text().to_string();
    is_identifier(&name).then_some(name)
}

/// The nearest `let [mut] binding = ..;` among `visible`, with its index.
/// A nearer `let` that binds the name through any other pattern
/// (destructuring, `ref`) shadows it unreadably, so nothing is returned.
fn binding_let(visible: &[ast::Stmt], binding: &str) -> Option<(usize, ast::LetStmt)> {
    visible
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, statement)| {
            let ast::Stmt::LetStmt(statement) = statement else {
                return None;
            };
            let pattern = statement.pat()?;
            let binds = pattern
                .syntax()
                .descendants()
                .filter_map(ast::IdentPat::cast)
                .any(|ident| ident.name().is_some_and(|name| name.text() == binding));
            binds.then(|| (index, statement.clone()))
        })
        .and_then(|(index, statement)| {
            let ast::Pat::IdentPat(ident) = statement.pat()? else {
                return None;
            };
            (ident.ref_token().is_none() && ident.pat().is_none() && statement.let_else().is_none())
                .then_some((index, statement))
        })
}

/// Whether `statements` (after the binding's `let`, before its use) write
/// `field` on `binding`: `binding = binding.field(5)` or `binding.field =
/// value` with a value not read from `binding`. `None` when `binding` is
/// reassigned from anything that is not its own setter chain, which leaves
/// what it holds unread.
fn binding_writes(
    statements: &[ast::Stmt],
    binding: &str,
    owner: OwnerCall<'_>,
    field: &str,
) -> Option<bool> {
    let mut written = false;
    for statement in statements {
        if !mentions_identifier(statement.syntax(), binding) {
            continue;
        }
        // A `let` reading the binding (`let retry = builder.build();`) leaves
        // it as it was unless it borrows it mutably.
        if let ast::Stmt::LetStmt(statement) = statement {
            if borrows_mutably(statement.syntax(), binding) {
                return None;
            }
            continue;
        }
        // Anything else touching the binding must be a recognized write.
        let ast::Stmt::ExprStmt(statement) = statement else {
            return None;
        };
        let Some(ast::Expr::BinExpr(assignment)) = statement.expr() else {
            return None;
        };
        if assignment.op_kind() != Some(ast::BinaryOp::Assignment { op: None }) {
            return None;
        }
        let (Some(target), Some(value)) = (assignment.lhs(), assignment.rhs()) else {
            return None;
        };
        match target {
            ast::Expr::PathExpr(path) if single_identifier(&path).as_deref() == Some(binding) => {
                let (root, chain) = chain_root(&value, owner, field);
                if matches!(chain, ChainWrite::Unknown) {
                    return None;
                }
                let rooted = matches!(&root, ast::Expr::PathExpr(path)
                    if single_identifier(path).as_deref() == Some(binding));
                if !rooted {
                    return None;
                }
                written |= matches!(chain, ChainWrite::Setter);
            }
            ast::Expr::FieldExpr(target)
                if target.name_ref().is_some_and(|name| name.text() == field)
                    && target.expr().is_some_and(|receiver| {
                        matches!(&receiver, ast::Expr::PathExpr(path)
                            if single_identifier(path).as_deref() == Some(binding))
                    }) =>
            {
                written |= !mentions_identifier(value.syntax(), binding);
            }
            _ => return None,
        }
    }
    Some(written)
}

/// Whether `node` holds `&mut binding`.
fn borrows_mutably(node: &SyntaxNode, binding: &str) -> bool {
    node.descendants()
        .filter_map(ast::RefExpr::cast)
        .any(|reference| {
            reference.mut_token().is_some()
                && reference.expr().is_some_and(|expr| {
                    matches!(&expr, ast::Expr::PathExpr(path)
                        if single_identifier(path).as_deref() == Some(binding))
                })
        })
}

/// Whether the owner type's one indexed method named `setter` plainly stores
/// its single argument in `field`: it takes `self` (by value or reference)
/// and one identifier parameter, and every mention of `field` in its body is
/// `self.field = arg`, a record field `field: arg` (or shorthand), or the
/// parameter itself. A body that adds, clamps or reads the field
/// (`self.attempts += n`, `n.min(self.attempts)`), an ambiguous or missing
/// method, or a free owner leaves the call unverified.
pub(in crate::analysis) fn setter_plainly_writes(
    index: &RustIndex,
    impl_type: &str,
    setter: &str,
    field: &str,
) -> bool {
    let mut candidates = index.functions().iter().filter(|function| {
        function.name == setter
            && !function.source_role.is_evidence_role()
            && OwnerCall::from_symbol(&function.id.0)
                .is_some_and(|candidate| candidate.impl_type == Some(impl_type))
    });
    let (Some(function), None) = (candidates.next(), candidates.next()) else {
        return false;
    };
    let Some(parse) = parse_clean_source_file(&function.body) else {
        return false;
    };
    let Some(method) = parse.tree().syntax().descendants().find_map(ast::Fn::cast) else {
        return false;
    };
    let Some(parameters) = method.param_list() else {
        return false;
    };
    let mut rest = parameters.params();
    let (Some(_), Some(parameter), None) = (parameters.self_param(), rest.next(), rest.next())
    else {
        return false;
    };
    let Some(ast::Pat::IdentPat(parameter)) = parameter.pat() else {
        return false;
    };
    let Some(argument) = parameter.name().map(|name| name.text().to_string()) else {
        return false;
    };
    let Some(body) = method.body() else {
        return false;
    };
    let mentions: Vec<_> = body
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT && token.text() == field)
        .collect();
    let mut stores = false;
    for token in &mentions {
        let Some(name) = token.parent().and_then(ast::NameRef::cast) else {
            return false;
        };
        let Some(parent) = name.syntax().parent() else {
            return false;
        };
        if let Some(target) = ast::FieldExpr::cast(parent.clone()) {
            let on_self = target.expr().is_some_and(|receiver| {
                matches!(&receiver, ast::Expr::PathExpr(path)
                    if path.path().is_some_and(|path| path.syntax().text() == "self"))
            });
            let stored = target
                .syntax()
                .parent()
                .and_then(ast::BinExpr::cast)
                .filter(|assignment| {
                    assignment.op_kind() == Some(ast::BinaryOp::Assignment { op: None })
                        && assignment
                            .lhs()
                            .is_some_and(|lhs| lhs.syntax() == target.syntax())
                        // A top-level statement of the method body, not a
                        // conditional or looped store.
                        && assignment
                            .syntax()
                            .parent()
                            .filter(|statement| ast::ExprStmt::can_cast(statement.kind()))
                            .and_then(|statement| statement.parent())
                            .and_then(|list| list.parent())
                            .is_some_and(|block| &block == body.syntax())
                })
                .and_then(|assignment| assignment.rhs())
                .is_some_and(|value| is_path_named(&value, &argument));
            if !(on_self && stored) {
                return false;
            }
            stores = true;
        } else if let Some(record_field) = ast::RecordExprField::cast(parent.clone()) {
            if !record_field
                .expr()
                .is_some_and(|value| is_path_named(&value, &argument))
            {
                return false;
            }
            stores = true;
        } else if let Some(read) = parameter_read(&parent).filter(|_| field == argument) {
            // `self.attempts = attempts` names the parameter on the right,
            // checked at the field mention; shorthand `Self { attempts, .. }`
            // stores it.
            stores |= read
                .syntax()
                .parent()
                .and_then(ast::RecordExprField::cast)
                .is_some_and(|record_field| record_field.name_ref().is_none());
        } else {
            return false;
        }
    }
    stores
}

/// The body of the one non-test inherent method `name` on `impl_type`,
/// shared by getter credit and the pushed-literal callee-write check. Two
/// exclusions keep the body the one the call site runs: functions in an
/// evidence role (tests, fixtures) are skipped, and so are trait impls
/// (`impl Trait for Type`), since a trait method may dispatch to another
/// impl's body. `None` when no candidate remains, or several do, or a test
/// or fixture also defines an inherent `name` on a type of that name (a
/// `#[cfg(test)] impl` the test build may run instead).
pub(in crate::analysis) fn inherent_method_body<'a>(
    index: &'a RustIndex,
    impl_type: &str,
    name: &str,
) -> Option<&'a str> {
    let named = || {
        index.functions().iter().filter(|function| {
            function.name == name
                && !function.id.0.contains(" for ")
                && OwnerCall::from_symbol(&function.id.0)
                    .is_some_and(|candidate| candidate.impl_type == Some(impl_type))
        })
    };
    if named().any(|function| function.source_role.is_evidence_role()) {
        return None;
    }
    let mut candidates = named();
    let (Some(function), None) = (candidates.next(), candidates.next()) else {
        return None;
    };
    Some(function.body.as_str())
}

/// RIPR-SPEC-0228 getter credit: whether `impl_type`'s method `getter`
/// takes only `&self` and its body is one tail expression returning the field
/// path `field` itself: `self.f`, `&self.f`, `&self.f[..]`, `self.f.clone()`
/// or `self.f.as_slice()`, in an inherent impl of `impl_type` resolved by
/// [`inherent_method_body`]. A body that reads another field, computes a value
/// from the field (`self.f.get(k).copied()`), or does anything else first,
/// and an ambiguous or missing method, give `false`: a method named after the
/// field is not evidence that it returns that field.
pub(in crate::analysis) fn getter_plainly_reads(
    index: &RustIndex,
    impl_type: &str,
    getter: &str,
    field: &str,
) -> bool {
    let Some(body) = inherent_method_body(index, impl_type, getter) else {
        return false;
    };
    let Some(parse) = parse_clean_source_file(body) else {
        return false;
    };
    let Some(method) = parse.tree().syntax().descendants().find_map(ast::Fn::cast) else {
        return false;
    };
    let takes_only_self_ref = method.param_list().is_some_and(|parameters| {
        parameters.params().next().is_none()
            && parameters.self_param().is_some_and(|receiver| {
                receiver.amp_token().is_some() && receiver.mut_token().is_none()
            })
    });
    let Some(body) = method.body().and_then(|body| body.stmt_list()) else {
        return false;
    };
    if !takes_only_self_ref || body.statements().next().is_some() {
        return false;
    }
    let Some(tail) = body.tail_expr() else {
        return false;
    };
    let text: String = tail
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    let read = format!("self.{field}");
    [
        read.clone(),
        format!("&{read}"),
        format!("&{read}[..]"),
        format!("{read}.clone()"),
        format!("{read}.as_slice()"),
    ]
    .contains(&text)
}

/// What a keyed getter returns for a missing key: an assertion whose
/// expected value equals it passes whether or not the insert ran.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::analysis) enum KeyedFallback {
    /// `self.f.get(k)` with no default: `None`.
    Absent,
    /// `.unwrap_or(<literal>)`.
    Literal(String),
    /// `.unwrap_or_default()`: zero, `""` or `false`.
    TypeDefault,
}

impl KeyedFallback {
    /// Whether the `assert_eq!` operand `expected` is a value the getter
    /// cannot return for a missing key. Anything that is not a plain
    /// literal (or `Some(..)` against [`KeyedFallback::Absent`]) cannot be
    /// told apart and gives `false`.
    pub(in crate::analysis) fn differs_from(&self, expected: &str) -> bool {
        let expected = expected.trim();
        match self {
            Self::Absent => expected.starts_with("Some("),
            Self::Literal(fallback) => literal_value(expected)
                .zip(literal_value(fallback))
                .is_some_and(|(expected, fallback)| expected != fallback),
            Self::TypeDefault => literal_value(expected).is_some_and(|value| match value {
                LiteralValue::Number(number) => number != 0.0,
                LiteralValue::Text(text) => !text.is_empty(),
                LiteralValue::Bool(value) => value,
                LiteralValue::Char(_) => true,
            }),
        }
    }
}

#[derive(Debug, PartialEq)]
enum LiteralValue {
    Number(f64),
    Text(String),
    Char(String),
    Bool(bool),
}

/// The value of a plain literal ([`is_plain_literal`]), or of a negated
/// number. A radix-prefixed or exponent number (`0x7`, `1e3`: an unknown
/// suffix after the digits) or anything else gives `None`.
fn literal_value(text: &str) -> Option<LiteralValue> {
    let text = text.trim();
    if !(is_plain_literal(text) || text.strip_prefix('-').is_some_and(is_plain_literal)) {
        return None;
    }
    match text {
        "true" => return Some(LiteralValue::Bool(true)),
        "false" => return Some(LiteralValue::Bool(false)),
        _ => {}
    }
    let inner = || text.get(1..text.len() - 1).map(str::to_string);
    if text.starts_with('"') {
        return inner().map(LiteralValue::Text);
    }
    if text.starts_with('\'') {
        return inner().map(LiteralValue::Char);
    }
    let digits: String = text.chars().filter(|ch| *ch != '_').collect();
    let number_end = digits
        .char_indices()
        .find(|(at, ch)| !(ch.is_ascii_digit() || *ch == '.' || (*at == 0 && *ch == '-')))
        .map_or(digits.len(), |(at, _)| at);
    let (number, suffix) = digits.split_at(number_end);
    const SUFFIXES: [&str; 15] = [
        "", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
        "f32", "f64",
    ];
    if !SUFFIXES.contains(&suffix) {
        return None;
    }
    number.parse::<f64>().ok().map(LiteralValue::Number)
}

/// Whether a keyed read's `key` is a plain literal (`"BOLT"`, `7`), which
/// names the same value wherever it is spelled.
pub(in crate::analysis) fn is_literal_key(key: &str) -> bool {
    literal_value(key).is_some()
}

/// Whether `function` (its source text) binds or assigns `name` anywhere in
/// its body (`let sku = ..`, `sku = ..`, `if let Some(sku)`, `|sku|`), so a
/// use of `name` there may not be the parameter. Fails closed: a body that
/// does not parse counts as rebinding it.
pub(in crate::analysis) fn parameter_rebound(function: &str, name: &str) -> bool {
    let Some(body) = parse_clean_source_file(function)
        .and_then(|parse| parse.tree().syntax().descendants().find_map(ast::Fn::cast))
        .and_then(|method| method.body())
    else {
        return true;
    };
    body.syntax().descendants().any(|node| {
        ast::IdentPat::cast(node.clone())
            .and_then(|pat| pat.name())
            .is_some_and(|bound| bound.text() == name)
            || ast::BinExpr::cast(node).is_some_and(|expr| {
                matches!(expr.op_kind(), Some(ast::BinaryOp::Assignment { .. }))
                    && expr
                        .lhs()
                        .is_some_and(|lhs| lhs.syntax().text().to_string().trim() == name)
            })
    })
}

/// Whether `function` (its source text) declares a return type. Fails
/// closed: a body that does not parse counts as returning a value.
pub(in crate::analysis) fn function_returns_value(function: &str) -> bool {
    parse_clean_source_file(function)
        .and_then(|parse| parse.tree().syntax().descendants().find_map(ast::Fn::cast))
        .is_none_or(|method| method.ret_type().is_some())
}

/// Upper bound on constructor delegations (`new` -> `default`) and owner
/// helper calls (`ship` -> `refresh` -> `on_hand`) the keyed checks follow.
const MAX_KEYED_HOPS: usize = 4;

/// RIPR-SPEC-0228 keyed reads: whether `impl_type::ctor()` builds a value
/// whose map field `field` holds no entries, so an entry a test reads back
/// after the owner call can only have come from a call in the test. The
/// constructor body must be one tail expression: a struct literal setting
/// `field` to an empty std collection (`BTreeMap::new()`,
/// `HashMap::default()`, `Default::default()`), or leaving it to a
/// `..Self::default()` spread; or a delegation (`Self::default()`,
/// `Shelf::with_capacity(4)`) to a constructor that does. The field must be
/// declared as such a collection. `default` (`T::default()`) resolves to an
/// inherent `default`, then a manual `impl Default`, then a derived
/// `Default`; [`TRAIT_DEFAULT`] (`Default::default()`) skips the inherent
/// method, which the trait call never runs. A nested path, a
/// statement in the body, an unresolved or ambiguous constructor and
/// anything else give `false`.
pub(in crate::analysis) fn constructor_starts_empty(
    index: &RustIndex,
    impl_type: &str,
    ctor: &str,
    field: &str,
) -> bool {
    !field.contains('.')
        && type_declared_once(index, impl_type)
        && starts_empty_within(index, impl_type, ctor, field, MAX_KEYED_HOPS)
}

/// Whether exactly one `struct impl_type` is declared across the index.
/// Methods resolve by bare type name, so two modules declaring the same
/// name may lend one type's getter or constructor to the other's test.
fn type_declared_once(index: &RustIndex, impl_type: &str) -> bool {
    declared_structs(index, impl_type).is_some_and(|found| found.len() == 1)
}

/// Every `struct impl_type` in the index; `None` when a file that may
/// declare it does not parse cleanly, so a hidden second declaration
/// cannot pass for one.
fn declared_structs(index: &RustIndex, impl_type: &str) -> Option<Vec<ast::Struct>> {
    let declaration = format!("struct {impl_type}");
    let mut found = Vec::new();
    for file in index
        .files()
        .values()
        .filter(|file| file.source.contains(&declaration))
    {
        let parse = parse_clean_source_file(&file.source)?;
        found.extend(
            parse
                .tree()
                .syntax()
                .descendants()
                .filter_map(ast::Struct::cast)
                .filter(|item| item.name().is_some_and(|name| name.text() == impl_type)),
        );
    }
    Some(found)
}

/// The `ctor` naming `Default::default()`, which always runs the trait
/// implementation even when the type also has an inherent `default`.
pub(in crate::analysis) const TRAIT_DEFAULT: &str = "Default::default";

fn starts_empty_within(
    index: &RustIndex,
    impl_type: &str,
    ctor: &str,
    field: &str,
    hops: usize,
) -> bool {
    let Some(hops) = hops.checked_sub(1) else {
        return false;
    };
    if ctor != "default" && ctor != TRAIT_DEFAULT {
        return inherent_method_body(index, impl_type, ctor)
            .is_some_and(|body| body_starts_empty(index, impl_type, body, field, hops));
    }
    let candidates = |inherent: bool| {
        index
            .functions()
            .iter()
            .filter(move |function| {
                function.name == "default"
                    && !function.source_role.is_evidence_role()
                    && function.id.0.contains(" for ") != inherent
                    && (inherent || function.id.0.contains("Default for "))
                    && OwnerCall::from_symbol(&function.id.0)
                        .is_some_and(|candidate| candidate.impl_type == Some(impl_type))
            })
            .map(|function| function.body.as_str())
            .collect::<Vec<_>>()
    };
    // An inherent `default` shadows the trait method at `T::default()`, but
    // never at `Default::default()`.
    let inherent = if ctor == TRAIT_DEFAULT {
        Vec::new()
    } else {
        candidates(true)
    };
    match (inherent.as_slice(), candidates(false).as_slice()) {
        ([body], _) | ([], [body]) => body_starts_empty(index, impl_type, body, field, hops),
        ([], []) => derived_default_starts_empty(index, impl_type, field),
        _ => false,
    }
}

fn body_starts_empty(
    index: &RustIndex,
    impl_type: &str,
    body: &str,
    field: &str,
    hops: usize,
) -> bool {
    let Some(block) = parse_clean_source_file(body)
        .and_then(|parse| parse.tree().syntax().descendants().find_map(ast::Fn::cast))
        .and_then(|method| method.body())
        .and_then(|body| body.stmt_list())
    else {
        return false;
    };
    if block.statements().next().is_some() {
        return false;
    }
    let compact = |node: &SyntaxNode| -> String {
        node.text()
            .to_string()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect()
    };
    let names_self_type = |path: &str| path == "Self" || path == impl_type;
    match block.tail_expr() {
        Some(ast::Expr::RecordExpr(record)) => {
            if !record
                .path()
                .is_some_and(|path| names_self_type(&compact(path.syntax())))
            {
                return false;
            }
            let Some(fields) = record.record_expr_field_list() else {
                return false;
            };
            let mut named = fields
                .fields()
                .filter(|entry| entry.field_name().is_some_and(|name| name.text() == field));
            if let Some(entry) = named.next() {
                // A shorthand `Self { stock }` reads a local, never an empty
                // collection path.
                // `Default::default()` builds whatever the field's type
                // defaults to, so the declaration must name a std collection.
                return entry
                    .expr()
                    .is_some_and(|value| is_empty_collection(&compact(value.syntax())))
                    && field_declared_as_std_collection(index, impl_type, field);
            }
            fields.spread().is_some_and(|spread| {
                let spread = compact(spread.syntax());
                let ctor = if spread == "Default::default()" {
                    TRAIT_DEFAULT
                } else if spread
                    .strip_suffix("::default()")
                    .is_some_and(names_self_type)
                {
                    "default"
                } else {
                    return false;
                };
                starts_empty_within(index, impl_type, ctor, field, hops)
            })
        }
        Some(ast::Expr::CallExpr(call)) => {
            let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
                return false;
            };
            let callee = compact(callee.syntax());
            callee
                .rsplit_once("::")
                .filter(|(owner, ctor)| names_self_type(owner) && is_identifier(ctor))
                .is_some_and(|(_, ctor)| starts_empty_within(index, impl_type, ctor, field, hops))
        }
        _ => false,
    }
}

/// Whether `impl_type`, declared once in the index, derives `Default` and
/// declares `field` as a std map or set, whose derived default is empty.
fn derived_default_starts_empty(index: &RustIndex, impl_type: &str, field: &str) -> bool {
    let Some(item) = declared_once(index, impl_type) else {
        return false;
    };
    let derives_default = item.attrs().any(|attr| {
        let text: String = attr
            .syntax()
            .text()
            .to_string()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect();
        text.starts_with("#[derive(")
            && text
                .trim_start_matches("#[derive(")
                .trim_end_matches(")]")
                .split(',')
                .any(|name| name == "Default" || name.ends_with("::Default"))
    });
    derives_default && struct_declares_std_collection(&item, field)
}

/// The one `struct impl_type` in the index, if exactly one parses.
fn declared_once(index: &RustIndex, impl_type: &str) -> Option<ast::Struct> {
    let [item] = <[ast::Struct; 1]>::try_from(declared_structs(index, impl_type)?).ok()?;
    Some(item)
}

/// Whether `impl_type`, declared once, declares `field` as a std map or set.
fn field_declared_as_std_collection(index: &RustIndex, impl_type: &str, field: &str) -> bool {
    declared_once(index, impl_type).is_some_and(|item| struct_declares_std_collection(&item, field))
}

fn struct_declares_std_collection(item: &ast::Struct, field: &str) -> bool {
    let Some(ast::FieldList::RecordFieldList(fields)) = item.field_list() else {
        return false;
    };
    fields.fields().any(|entry| {
        entry.name().is_some_and(|name| name.text() == field)
            && entry.ty().is_some_and(|ty| {
                let ty: String = ty
                    .syntax()
                    .text()
                    .to_string()
                    .chars()
                    .filter(|ch| !ch.is_whitespace())
                    .collect();
                let path = ty.split('<').next().unwrap_or_default();
                let path = path.strip_prefix("::").unwrap_or(path);
                if let Some(name) = path.strip_prefix("std::collections::") {
                    return EMPTY_COLLECTIONS.contains(&name);
                }
                EMPTY_COLLECTIONS.contains(&path) && bare_name_is_std(item, path)
            })
    })
}

/// Whether the bare collection name `name` in `item`'s file is the std
/// type: the struct's own module imports it from `std::collections`
/// without renaming, no other import in the file names it,
/// and neither the struct's generics nor any item in the file reuse the
/// name (`mod seeded { pub struct BTreeMap .. }` with `use
/// seeded::BTreeMap`, `type HashMap = ..`, `struct Bin<BTreeMap>`).
fn bare_name_is_std(item: &ast::Struct, name: &str) -> bool {
    let Some(file) = item.syntax().ancestors().find_map(ast::SourceFile::cast) else {
        return false;
    };
    let names_it = |node: &SyntaxNode| {
        node.descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .any(|token| token.kind() == SyntaxKind::IDENT && token.text() == name)
    };
    if item
        .generic_param_list()
        .is_some_and(|generics| names_it(generics.syntax()))
    {
        return false;
    }
    // Only an import beside the struct, in the same module, names its type.
    let scope = item.syntax().parent();
    let mut imported = false;
    for node in file.syntax().descendants() {
        if let Some(import) = ast::Use::cast(node.clone()) {
            if !names_it(import.syntax()) {
                continue;
            }
            if import.syntax().parent() != scope {
                return false;
            }
            let text: String = import
                .syntax()
                .text()
                .to_string()
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .collect();
            let renames = import
                .syntax()
                .descendants()
                .any(|node| node.kind() == SyntaxKind::RENAME);
            let from_std = text.starts_with("usestd::collections::")
                || text.starts_with("use::std::collections::");
            if renames || !from_std {
                return false;
            }
            imported = true;
        } else if let Some(declared) = ast::Name::cast(node)
            && declared.text() == name
        {
            return false;
        }
    }
    imported
}

/// Std maps and sets, whose `new()` and `default()` are empty. Matched by
/// last path segment, so third-party look-alikes are left out.
const EMPTY_COLLECTIONS: [&str; 4] = ["BTreeMap", "HashMap", "BTreeSet", "HashSet"];

/// `BTreeMap::new()`, `std::collections::HashMap::<K, V>::default()` or
/// `Default::default()`, whitespace removed.
fn is_empty_collection(expression: &str) -> bool {
    if expression == "Default::default()" {
        return true;
    }
    let Some(path) = expression
        .strip_suffix("::new()")
        .or_else(|| expression.strip_suffix("::default()"))
    else {
        return false;
    };
    let path = path.split("::<").next().unwrap_or_default();
    let path = path.strip_prefix("std::collections::").unwrap_or(path);
    EMPTY_COLLECTIONS.contains(&path)
}

/// RIPR-SPEC-0228 keyed reads: whether the owner (`owner_body`, first line
/// `owner_start_line`) touches the map field `field` only through the
/// insert statement on `probe_line` and read-only lookups
/// (`self.f.get(..)`, `.contains_key(..)`, `.len()`, `.is_empty()`), and
/// every `self.m(..)` helper it calls does the same. A second insert, an
/// `entry(..)` update or a helper that rewrites the entry would decide what
/// the test reads instead of the probe. A bare `self` (handed to a free
/// function), a helper that does not resolve to one inherent method of the
/// owner's impl type (from its symbol `owner_id`), or a helper chain deeper
/// than [`MAX_KEYED_HOPS`] (a recursive helper) gives `false`.
pub(in crate::analysis) fn owner_touches_field_only_at(
    index: &RustIndex,
    owner_id: &str,
    owner_body: &str,
    owner_start_line: usize,
    probe_line: usize,
    field: &str,
) -> bool {
    let mut masked = crate::analysis::extract::mask_comments_and_strings(owner_body);
    let Some(lines_before) = probe_line.checked_sub(owner_start_line) else {
        return false;
    };
    let line_at: usize = masked
        .split_inclusive('\n')
        .take(lines_before)
        .map(str::len)
        .sum();
    let Some(end) = masked
        .get(line_at..)
        .and_then(|rest| rest.find(';'))
        .map(|at| line_at + at)
    else {
        return false;
    };
    masked.replace_range(line_at..end, &" ".repeat(end - line_at));
    let Some(impl_type) = OwnerCall::from_symbol(owner_id).and_then(|owner| owner.impl_type())
    else {
        return false;
    };
    let mut verified = Vec::new();
    method_touches_field_read_only(
        index,
        impl_type,
        &masked,
        field,
        &mut verified,
        MAX_KEYED_HOPS,
    )
}

fn method_touches_field_read_only(
    index: &RustIndex,
    impl_type: &str,
    masked: &str,
    field: &str,
    verified: &mut Vec<String>,
    hops: usize,
) -> bool {
    let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    // The signature's `&mut self` is not a use.
    let Some(body_start) = masked.find('{') else {
        return false;
    };
    let body = &masked[body_start..];
    body.match_indices("self").all(|(at, word)| {
        if body[..at].chars().next_back().is_some_and(ident) {
            return true;
        }
        let rest = &body[at + word.len()..];
        if rest.starts_with(ident) {
            return true;
        }
        let Some(member) = rest.strip_prefix('.') else {
            return false;
        };
        let name_len = member.find(|ch: char| !ident(ch)).unwrap_or(member.len());
        let (name, after) = member.split_at(name_len);
        if name == field {
            return [".get(", ".contains_key(", ".len()", ".is_empty()"]
                .iter()
                .any(|read| after.starts_with(read));
        }
        if !after.starts_with('(') {
            return true;
        }
        // A helper already found read-only need not be walked again.
        if verified.iter().any(|seen| seen == name) {
            return true;
        }
        let Some(next) = hops.checked_sub(1) else {
            return false;
        };
        let Some(callee) = inherent_method_body(index, impl_type, name) else {
            return false;
        };
        let callee = crate::analysis::extract::mask_comments_and_strings(callee);
        let read_only =
            method_touches_field_read_only(index, impl_type, &callee, field, verified, next);
        if read_only {
            verified.push(name.to_string());
        }
        read_only
    })
}

/// RIPR-SPEC-0228 keyed reads: whether `impl_type`'s inherent method
/// `method`, called by a test on its binding before the owner call, can
/// never store the literal `expected` in the map field `field`. Its body
/// (and every `self.m(..)` helper it calls) must spell no literal equal to
/// `expected` (`load_defaults` inserting `("K", 5)` before `put("K", 5)`
/// and `assert_eq!(.., 5)`), must not hand `self` or `&mut self.f` to
/// other code, and may write `self.<field>` only as
/// `self.<field>.insert(k, v)` or `*self.<field>.entry(k).or_insert(0)
/// += v` (or `.or_default()`) with `v` a parameter (optionally `.clone()`d
/// or `.to_owned()`; a conversion such as `.into()` or `.to_string()` turns
/// `true` into 1 or `5` into `"5"`): a constant, another field, or a function
/// result (`SEED`, `self.base`, `five()`, `self.m = Self::defaults()`)
/// may hold the expected value under another name. A `mut` or shadowed
/// parameter (`let qty = SEED;`) does not count, and a helper is followed
/// only when every argument is a parameter or a literal. The method and its
/// helpers may write the field at most once, with no macro, loop or closure
/// in any body. The test passes each parameter a literal other than
/// `expected`. `Some` says how the method writes the field; an unresolved
/// or ambiguous method gives `None`.
pub(in crate::analysis) fn method_cannot_store(
    index: &RustIndex,
    impl_type: &str,
    method: &str,
    field: &str,
    expected: &str,
) -> Option<EarlierWrite> {
    let writes = std::cell::Cell::new(0);
    let accumulates = std::cell::Cell::new(false);
    cannot_store_within(
        index,
        impl_type,
        method,
        field,
        expected,
        (&writes, &accumulates),
        MAX_KEYED_HOPS,
    )
    .then(|| match (writes.get(), accumulates.get()) {
        (0, _) => EarlierWrite::Reads,
        (_, false) => EarlierWrite::Overwrites,
        (_, true) => EarlierWrite::Accumulates,
    })
}

/// How a test's earlier call that [`method_cannot_store`] admits writes the
/// map field. Each call alone leaves the key at a value other than the
/// expected one, but an accumulating write adds to what an earlier call
/// stored (`add("K", 2); add("K", 3)` reaches 5), so the test may make it
/// only when no other earlier call writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum EarlierWrite {
    /// The method only reads the field.
    Reads,
    /// The method overwrites one entry with a parameter (`insert(k, v)`).
    Overwrites,
    /// The method adds a parameter to an entry (`entry(k).or_insert(0) += v`).
    Accumulates,
}

/// `writes` counts the field writes seen across the method and its helpers:
/// two (`+= 2; += qty`, or one helper called twice) can sum to the expected
/// value from literals that each differ from it.
fn cannot_store_within(
    index: &RustIndex,
    impl_type: &str,
    method: &str,
    field: &str,
    expected: &str,
    (writes, accumulates): (&std::cell::Cell<usize>, &std::cell::Cell<bool>),
    hops: usize,
) -> bool {
    let Some(hops) = hops.checked_sub(1) else {
        return false;
    };
    let Some(function) = inherent_method_body(index, impl_type, method)
        .and_then(parse_clean_source_file)
        .and_then(|parse| parse.tree().syntax().descendants().find_map(ast::Fn::cast))
    else {
        return false;
    };
    let parameters: Vec<String> = function
        .param_list()
        .into_iter()
        .flat_map(|list| list.params().collect::<Vec<_>>())
        .filter_map(|parameter| match parameter.pat() {
            // A `mut` parameter can be reassigned before it is stored.
            Some(ast::Pat::IdentPat(pat)) if pat.mut_token().is_none() => {
                pat.name().map(|name| name.text().to_string())
            }
            _ => None,
        })
        .collect();
    let Some(block) = function.body() else {
        return false;
    };
    // `let qty = SEED;` (or a `for`/`match`/closure binding) shadows the
    // parameter, so its name no longer carries the test's literal.
    let shadows_parameter = block
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .any(|pat| {
            pat.name()
                .is_some_and(|name| parameters.iter().any(|p| p.as_str() == name.text()))
        });
    if shadows_parameter {
        return false;
    }
    // A macro (`shadow!(qty)`) can rebind a parameter out of the parser's
    // sight, and a loop or closure can repeat a write.
    let opaque_or_repeating = block.syntax().descendants().any(|node| {
        matches!(
            node.kind(),
            SyntaxKind::MACRO_CALL
                | SyntaxKind::FOR_EXPR
                | SyntaxKind::WHILE_EXPR
                | SyntaxKind::LOOP_EXPR
                | SyntaxKind::CLOSURE_EXPR
        )
    });
    if opaque_or_repeating {
        return false;
    }
    // `-5` lexes as `-` and `5`; compare magnitudes so the sign never hides
    // a match.
    let magnitude = expected.trim().trim_start_matches('-');
    let spells_expected = block
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .any(|token| {
            matches!(
                token.kind(),
                SyntaxKind::INT_NUMBER
                    | SyntaxKind::FLOAT_NUMBER
                    | SyntaxKind::STRING
                    | SyntaxKind::CHAR
                    | SyntaxKind::TRUE_KW
                    | SyntaxKind::FALSE_KW
            ) && literals_equal(token.text(), magnitude) != Some(false)
        });
    if spells_expected {
        return false;
    }
    let masked =
        crate::analysis::extract::mask_comments_and_strings(&block.syntax().text().to_string());
    let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    masked.match_indices("self").all(|(at, word)| {
        if masked[..at].chars().next_back().is_some_and(ident) {
            return true;
        }
        let rest = &masked[at + word.len()..];
        if rest.starts_with(ident) {
            return true;
        }
        if masked[..at].trim_end().ends_with("&mut") {
            return false;
        }
        let Some(member) = rest.strip_prefix('.') else {
            return false;
        };
        let name_len = member.find(|ch: char| !ident(ch)).unwrap_or(member.len());
        let (name, after) = member.split_at(name_len);
        if name == field {
            if [".insert", ".entry"]
                .iter()
                .any(|write| after.starts_with(write))
            {
                accumulates.set(accumulates.get() || after.starts_with(".entry"));
                writes.set(writes.get() + 1);
                if writes.get() > 1 {
                    return false;
                }
            }
            return field_write_takes_parameter(after, &parameters);
        }
        if !after.starts_with('(') {
            return true;
        }
        // A helper's parameters carry the test's literals only when this
        // call passes it parameters or literals (`self.put(sku, SEED)`
        // does not).
        super::activation::call_arguments(after, "").is_some_and(|arguments| {
            arguments.iter().all(|argument| {
                let argument = argument.trim().trim_start_matches('&');
                literal_value(argument).is_some() || parameter_value(argument, &parameters)
            })
        }) && cannot_store_within(
            index,
            impl_type,
            name,
            field,
            expected,
            (writes, accumulates),
            hops,
        )
    })
}

/// Whether `after`, the masked text following `self.<field>`, reads the map
/// or writes it only with a parameter value: `.get(`, `.contains_key(`,
/// `.len()`, `.is_empty()`, `.insert(k, v)`, or `.entry(k).or_insert(0)
/// += v` (`.or_default()` too), `v` a parameter as [`method_cannot_store`]
/// describes. A nonzero `or_insert` start could sum with `v` to the expected
/// value in one call; [`EarlierWrite::Accumulates`] keeps two such calls
/// from summing to it.
fn field_write_takes_parameter(after: &str, parameters: &[String]) -> bool {
    let parameter_value = |value: &str| parameter_value(value, parameters);
    if [".get(", ".contains_key(", ".len()", ".is_empty()"]
        .iter()
        .any(|read| after.starts_with(read))
    {
        return true;
    }
    if let Some(arguments) = after.strip_prefix(".insert") {
        return super::activation::call_arguments(arguments, "")
            .is_some_and(|arguments| arguments.len() == 2 && parameter_value(&arguments[1]));
    }
    let Some(entry) = after.strip_prefix(".entry") else {
        return false;
    };
    let Some(close) = entry.strip_prefix('(').and_then(|_| {
        let mut depth = 0usize;
        entry.char_indices().find_map(|(at, ch)| match ch {
            '(' => {
                depth += 1;
                None
            }
            ')' => {
                depth -= 1;
                (depth == 0).then_some(at)
            }
            _ => None,
        })
    }) else {
        return false;
    };
    let rest = entry[close + 1..].trim_start();
    let rest = if let Some(rest) = rest.strip_prefix(".or_default()") {
        rest
    } else if let Some(rest) = rest.strip_prefix(".or_insert(") {
        let Some(end) = rest.find(')') else {
            return false;
        };
        if literals_equal(&rest[..end], "0") != Some(true) {
            return false;
        }
        &rest[end + 1..]
    } else {
        return false;
    };
    rest.trim_start()
        .strip_prefix("+=")
        .and_then(|value| value.split_once(';'))
        .is_some_and(|(value, _)| parameter_value(value))
}

/// Whether `value` is one of `parameters`, optionally `.clone()`d or
/// `.to_owned()`, so it holds the literal the test passed, unconverted.
fn parameter_value(value: &str, parameters: &[String]) -> bool {
    let mut value = value.trim();
    while let Some(inner) = [".clone()", ".to_owned()"]
        .iter()
        .find_map(|suffix| value.strip_suffix(suffix))
    {
        value = inner.trim_end();
    }
    parameters.iter().any(|parameter| parameter == value)
}

/// RIPR-SPEC-0228 keyed reads: whether two plain literals ([`literal_value`])
/// hold the same value (`5`, `5u32` and `5_u32` do). `None` when either is
/// not a plain literal.
pub(in crate::analysis) fn literals_equal(left: &str, right: &str) -> Option<bool> {
    Some(literal_value(left)? == literal_value(right)?)
}

/// RIPR-SPEC-0228 keyed getter credit: whether `impl_type`'s method
/// `getter` takes `&self` and one parameter `k` and its body is one tail
/// expression that looks `k` up in the field path `field`:
/// `self.f.get(k)` or `self.f.get(&k)`, optionally followed by `.copied()`
/// or `.cloned()`, then optionally by `.unwrap_or_default()` or
/// `.unwrap_or(<literal>)`. The method resolves as in
/// [`getter_plainly_reads`]; anything else (another field, another key,
/// arithmetic on the entry, a statement first) gives `None`. `Some` carries
/// what the getter returns for a key the map does not hold.
pub(in crate::analysis) fn getter_plainly_reads_key(
    index: &RustIndex,
    impl_type: &str,
    getter: &str,
    field: &str,
) -> Option<KeyedFallback> {
    let body = inherent_method_body(index, impl_type, getter)?;
    let parse = parse_clean_source_file(body)?;
    let method = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let parameters = method.param_list()?;
    let shared_self = parameters
        .self_param()
        .is_some_and(|receiver| receiver.amp_token().is_some() && receiver.mut_token().is_none());
    let mut params = parameters.params();
    let key = match (params.next(), params.next()) {
        (Some(param), None) => match param.pat() {
            Some(ast::Pat::IdentPat(pat))
                if pat.ref_token().is_none() && pat.mut_token().is_none() =>
            {
                pat.name().map(|name| name.text().to_string())
            }
            _ => None,
        },
        _ => None,
    };
    let (true, Some(key)) = (shared_self, key) else {
        return None;
    };
    let body = method.body().and_then(|body| body.stmt_list())?;
    if body.statements().next().is_some() {
        return None;
    }
    let tail = body.tail_expr()?;
    let text: String = tail
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    let rest = [
        format!("self.{field}.get({key})"),
        format!("self.{field}.get(&{key})"),
    ]
    .iter()
    .find_map(|lookup| text.strip_prefix(lookup.as_str()))?;
    let rest = rest
        .strip_prefix(".copied()")
        .or_else(|| rest.strip_prefix(".cloned()"))
        .unwrap_or(rest);
    if rest.is_empty() {
        return Some(KeyedFallback::Absent);
    }
    if rest == ".unwrap_or_default()" {
        return Some(KeyedFallback::TypeDefault);
    }
    if !rest.starts_with(".unwrap_or(") {
        return None;
    }
    // The whitespace-free `text` only matches the shape; the default comes
    // from the syntax tree so a string default keeps its inner spaces.
    let call = ast::MethodCallExpr::cast(tail.syntax().clone())?;
    if call.name_ref()?.text() != "unwrap_or" {
        return None;
    }
    let mut arguments = call.arg_list()?.args();
    let default = match (arguments.next(), arguments.next()) {
        (Some(default), None) => default.syntax().text().to_string(),
        _ => return None,
    };
    is_plain_literal(&default).then_some(KeyedFallback::Literal(default))
}

/// A number, `true`/`false`, or a string or char literal without escapes:
/// a default that cannot read the receiver or the key.
fn is_plain_literal(text: &str) -> bool {
    let quoted = |quote: char| {
        text.len() >= 2
            && text.starts_with(quote)
            && text.ends_with(quote)
            && text
                .get(1..text.len() - 1)
                .is_some_and(|inner| !inner.contains([quote, '\\']))
    };
    matches!(text, "true" | "false")
        || quoted('"')
        || quoted('\'')
        || (text.starts_with(|ch: char| ch.is_ascii_digit())
            && text
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.'))
}

fn is_path_named(expression: &ast::Expr, name: &str) -> bool {
    matches!(expression, ast::Expr::PathExpr(path)
        if single_identifier(path).as_deref() == Some(name))
}

/// The plain variable read (`attempts`) whose single path segment is a
/// `NameRef`'s parent.
fn parameter_read(parent: &SyntaxNode) -> Option<ast::PathExpr> {
    ast::PathSegment::cast(parent.clone())
        .and_then(|segment| segment.syntax().parent())
        .and_then(ast::Path::cast)
        .filter(|path| path.qualifier().is_none())
        .and_then(|path| path.syntax().parent())
        .and_then(ast::PathExpr::cast)
}

fn mentions_identifier(node: &SyntaxNode, name: &str) -> bool {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .any(|token| token.kind() == SyntaxKind::IDENT && token.text() == name)
}

/// The statements that run before `node` in straight-line order: for each
/// enclosing block, its statements that end before the branch holding
/// `node`, outermost block first. Stops at a closure or nested function, whose
/// body runs at another time.
pub(super) fn visible_statements_before(node: &SyntaxNode) -> Vec<ast::Stmt> {
    let mut levels = Vec::new();
    let mut child = node.clone();
    while let Some(parent) = child.parent() {
        if ast::ClosureExpr::can_cast(parent.kind()) || ast::Fn::can_cast(parent.kind()) {
            break;
        }
        if ast::StmtList::can_cast(parent.kind()) {
            let start = child.text_range().start();
            let level: Vec<ast::Stmt> = parent
                .children()
                .filter(|statement| statement.text_range().end() <= start)
                .filter_map(ast::Stmt::cast)
                .collect();
            levels.push(level);
        }
        child = parent;
    }
    levels.into_iter().rev().flatten().collect()
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

#[cfg(test)]
mod tests;
