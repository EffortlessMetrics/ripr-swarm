//! Credit-side prefix safety. Native tokens keep comments, escaped strings and
//! multiline strings from hiding executable escapes or inventing new ones.

use super::PythonOwner;
use super::source_utils::SourceText;
use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex};
use rustpython_parser::ast::{self, ExprContext, Fold, Ranged};
use rustpython_parser::text_size::TextRange;
use std::path::Path;

/// One module's native token stream, lexed once and replayed for every
/// changed line of that module (#16443). Without it each changed line lexed
/// the whole prefix again, so a diff of many changed lines inside one large
/// function cost O(changed lines x file).
struct LexedSource {
    source: String,
    /// Byte offset of the start of every physical line.
    line_starts: Vec<usize>,
    /// Every token the lexer produced before its first error, with its
    /// range and the 1-indexed line of its start.
    tokens: Vec<(Tok, TextRange, usize)>,
    /// Whether the lexer stopped on an error after `tokens`.
    errored: bool,
}

impl LexedSource {
    fn new(source: &str) -> Self {
        #[cfg(test)]
        PREFIX_LEXES.with(|count| count.set(count.get() + 1));
        let text = SourceText::new(source);
        let line_starts = std::iter::once(0)
            .chain(source.match_indices('\n').map(|(offset, _)| offset + 1))
            .collect();
        let mut tokens = Vec::new();
        let mut errored = false;
        for result in lex(source, Mode::Module) {
            let Ok((token, range)) = result else {
                errored = true;
                break;
            };
            let line = text.line_for_offset(usize::from(range.start()));
            tokens.push((token, range, line));
        }
        Self {
            source: source.to_owned(),
            line_starts,
            tokens,
            errored,
        }
    }
}

// The changed lines of one owner arrive together, so one cached module is
// enough. Only source-derived tokens are kept, never an owner's answer.
thread_local! {
    static LAST_LEXED: std::cell::RefCell<Option<std::rc::Rc<LexedSource>>> =
        const { std::cell::RefCell::new(None) };
    #[cfg(test)]
    static PREFIX_LEXES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn lexed_source(source: &str) -> std::rc::Rc<LexedSource> {
    LAST_LEXED.with_borrow_mut(|last| match last {
        Some(lexed) if lexed.source == source => std::rc::Rc::clone(lexed),
        _ => std::rc::Rc::clone(last.insert(std::rc::Rc::new(LexedSource::new(source)))),
    })
}

/// The strict reading of [`prefix_line_ends`].
#[cfg(test)]
pub(super) fn safe_prefix_line_ends(
    owner: &PythonOwner,
    source: &str,
    changed_index: usize,
) -> Option<Vec<Option<usize>>> {
    prefix_line_ends(owner, source, changed_index, false)
}

/// Last significant byte on each physical prefix line. Interior string lines
/// and comment-only lines have no entry. Unknown execution/binding syntax
/// refuses only the new guarded-write credit, leaving direct writes unchanged.
/// `bare_tests` also admits an `if` header that ends in a name (`if not port:`):
/// its colon opens the block and writes nothing.
pub(super) fn prefix_line_ends(
    owner: &PythonOwner,
    source: &str,
    changed_index: usize,
    bare_tests: bool,
) -> Option<Vec<Option<usize>>> {
    let lexed = lexed_source(source);
    let starts = &lexed.line_starts;
    // Below the whole `def` header: an annotated parameter on a continuation
    // line (`kind: str,`) is not a body statement that writes it (#15292).
    let body_start = *starts.get(super::guard_activation::owner_body_start(source, owner))?;
    let changed_start = *starts.get(changed_index)?;
    let mut ends = vec![None; changed_index];
    let mut tokens: Vec<&Tok> = Vec::new();
    // The cached stream replays exactly what the lexer yielded: its tokens,
    // then its error, if any, at the same position.
    let replay = lexed
        .tokens
        .iter()
        .map(Ok)
        .chain(lexed.errored.then_some(Err(())));
    for result in replay {
        let (token, range, token_line) = result.ok()?;
        let start = usize::from(range.start());
        if start >= changed_start {
            if *token_line > changed_index + 1 {
                break;
            }
            // The effect parser admits the first assignment on a line. A
            // second statement can immediately mask it before any later row.
            if matches!(token, Tok::Semi) {
                return None;
            }
            continue;
        }
        if start < body_start {
            continue;
        }
        if matches!(
            token,
            Tok::Newline | Tok::Indent | Tok::Dedent | Tok::EndOfFile
        ) {
            tokens.push(token);
            continue;
        }
        match token {
            Tok::Return
            | Tok::Raise
            | Tok::Assert
            | Tok::Break
            | Tok::Continue
            | Tok::Yield
            | Tok::While
            | Tok::Try
            | Tok::With
            | Tok::Except
            | Tok::Finally
            | Tok::Match => return None,
            // Formatted strings contain executable expressions; their token
            // does not expose the embedded calls or binding targets.
            Tok::String { kind, .. } if kind.is_any_fstring() => return None,
            // Python normalizes identifiers with NFKC. Refuse unreadable
            // spellings instead of confusing a distinct spelling with a name.
            Tok::Name { name }
                if !source
                    .get(start..usize::from(range.end()))?
                    .chars()
                    .all(crate::analysis::folds_to_itself)
                    || matches!(name.as_str(), "exit" | "quit" | "_exit") =>
            {
                return None;
            }
            _ => {}
        }
        let line = token_line.checked_sub(1)?;
        let line_end = starts.get(line + 1).copied().unwrap_or(source.len());
        *ends.get_mut(line)? = Some(usize::from(range.end()).min(line_end));
        tokens.push(token);
    }
    for (index, &token) in tokens.iter().enumerate() {
        let Tok::Name { name } = token else { continue };
        if !matches!(name.as_str(), "self" | "cls")
            && !owner
                .parameters
                .iter()
                .any(|parameter| parameter.name == *name)
        {
            continue;
        }
        if index > 0 && matches!(tokens[index - 1], Tok::Dot) {
            continue;
        }
        let tail = &tokens[index + 1..];
        let statement = tokens[..index]
            .iter()
            .rev()
            .take_while(|token| !matches!(token, Tok::Newline | Tok::Semi))
            .collect::<Vec<_>>();
        let declaration = statement
            .iter()
            .any(|token| matches!(token, Tok::Import | Tok::From | Tok::Del));
        if matches!(tail.first(), Some(Tok::Dot)) && !declaration {
            continue;
        }
        let definition = matches!(statement.first(), Some(Tok::Def | Tok::Class | Tok::As));
        // Formal parameters of a nested definition do not bind this owner.
        // Named expressions in defaults/annotations still execute here.
        let nested_header = statement
            .iter()
            .any(|token| matches!(token, Tok::Def | Tok::Class));
        if nested_header && !definition && !matches!(tail.first(), Some(Tok::ColonEqual)) {
            continue;
        }
        // Only a top-level `in` ends a loop target. Membership inside a
        // subscript target must not hide a later receiver/parameter target.
        let mut depth = 0usize;
        let mut loop_target = false;
        for token in statement.iter().rev() {
            match token {
                Tok::For => loop_target = true,
                Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
                Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth = depth.saturating_sub(1),
                Tok::In if depth == 0 => loop_target = false,
                _ => {}
            }
        }
        let header_end = bare_tests
            && matches!(tail, [Tok::Colon, Tok::Newline, ..])
            && matches!(statement_start(&statement), Some(Tok::If));
        if declaration || definition || loop_target || (target_is_written(tail) && !header_end) {
            return None;
        }
    }
    Some(ends)
}

/// The first token of a statement read backwards, past its indentation.
fn statement_start<'a>(reversed: &[&&'a Tok]) -> Option<&'a Tok> {
    reversed
        .iter()
        .rev()
        .map(|token| **token)
        .find(|token| !matches!(token, Tok::Indent | Tok::Dedent))
}

fn binding_operator(token: &Tok) -> bool {
    matches!(
        token,
        Tok::Equal
            | Tok::ColonEqual
            | Tok::Colon
            | Tok::PlusEqual
            | Tok::MinusEqual
            | Tok::StarEqual
            | Tok::SlashEqual
            | Tok::PercentEqual
            | Tok::DoubleStarEqual
            | Tok::DoubleSlashEqual
            | Tok::LeftShiftEqual
            | Tok::RightShiftEqual
            | Tok::VbarEqual
            | Tok::AmperEqual
            | Tok::CircumflexEqual
            | Tok::AtEqual
    )
}

/// A later explicit write to this channel can replace the changed value.
/// Receiver aliases are deliberately not inferred: a same-named field on an
/// unknown receiver withholds new guard credit. Dynamic helper effects remain
/// outside this bounded reader, as for the existing direct-write path.
pub(super) fn field_retained_after(source: &str, start: usize, end: usize, attr: &str) -> bool {
    for result in lex(source, Mode::Module) {
        let Ok((token, range)) = result else {
            return false;
        };
        let offset = usize::from(range.start());
        if offset >= end {
            break;
        }
        if offset < start {
            continue;
        }
        match &token {
            Tok::Name { name }
                if !name.chars().all(crate::analysis::folds_to_itself)
                    || matches!(name.as_str(), "setattr" | "delattr") =>
            {
                return false;
            }
            Tok::String { kind, .. } if kind.is_any_fstring() => return false,
            _ => {}
        }
    }
    let Ok(module) = super::source_facts::parse_module_result(Path::new("<guard-channel>"), source)
    else {
        return false;
    };
    FieldStores { start, end, attr }.fold_mod(module).is_ok()
}

/// Native target contexts distinguish writes from reads in a dictionary, slice,
/// truthiness condition or keyword call. They also include loop/comprehension
/// targets, which can replace the field without an assignment operator.
struct FieldStores<'a> {
    start: usize,
    end: usize,
    attr: &'a str,
}

impl Fold<TextRange> for FieldStores<'_> {
    type TargetU = TextRange;
    type Error = ();
    type UserContext = ();

    fn will_map_user(&mut self, _: &TextRange) {}

    fn map_user(&mut self, range: TextRange, _: ()) -> Result<TextRange, ()> {
        Ok(range)
    }

    fn fold_stmt(&mut self, node: ast::Stmt) -> Result<ast::Stmt, ()> {
        let value = match &node {
            ast::Stmt::Assign(statement) => Some(statement.value.as_ref()),
            ast::Stmt::AugAssign(statement) => Some(statement.value.as_ref()),
            ast::Stmt::AnnAssign(statement) => statement.value.as_deref(),
            _ => None,
        };
        let previous_start = self.start;
        if value.is_some_and(|value| {
            usize::from(value.range().start()) <= self.start
                && self.start < usize::from(value.range().end())
        }) {
            // Assignment stores after its RHS call. Include its target even
            // when spelled before that call, without including an earlier
            // semicolon-separated setup statement on the same physical line.
            self.start = usize::from(node.range().start());
        }
        let result = ast::fold::fold_stmt(self, node);
        self.start = previous_start;
        result
    }

    fn fold_expr_attribute(&mut self, node: ast::ExprAttribute) -> Result<ast::ExprAttribute, ()> {
        let offset = usize::from(node.range.start());
        if offset >= self.start
            && offset < self.end
            && (node.attr.as_str() == self.attr || node.attr.as_str() == "__dict__")
            && matches!(node.ctx, ExprContext::Store | ExprContext::Del)
        {
            return Err(());
        }
        ast::fold::fold_expr_attribute(self, node)
    }

    fn fold_expr_subscript(&mut self, node: ast::ExprSubscript) -> Result<ast::ExprSubscript, ()> {
        let offset = usize::from(node.range.start());
        if (self.start..self.end).contains(&offset)
            && matches!(node.ctx, ExprContext::Store | ExprContext::Del)
            && instance_namespace(&node.value)
            && can_name_field(&node.slice, self.attr)
        {
            return Err(());
        }
        ast::fold::fold_expr_subscript(self, node)
    }

    fn fold_expr_call(&mut self, node: ast::ExprCall) -> Result<ast::ExprCall, ()> {
        // The mutation happens after argument evaluation, even when an
        // argument is the owner call that opens the observation interval.
        let completed = usize::from(node.range.end());
        if self.start < completed
            && completed <= self.end
            && let ast::Expr::Attribute(method) = node.func.as_ref()
            && matches!(method.attr.as_str(), "__setattr__" | "__delattr__")
        {
            // For either a bound or unbound method the field immediately
            // precedes the value on a set, and is the final argument on a delete.
            let value_arguments = usize::from(method.attr.as_str() == "__setattr__");
            if !node.keywords.is_empty()
                || node
                    .args
                    .iter()
                    .any(|arg| matches!(arg, ast::Expr::Starred(_)))
                || node
                    .args
                    .iter()
                    .rev()
                    .nth(value_arguments)
                    .is_none_or(|key| {
                        can_name_field(key, self.attr) || can_name_field(key, "__dict__")
                    })
            {
                return Err(());
            }
        }
        if self.start < completed
            && completed <= self.end
            && let ast::Expr::Attribute(method) = node.func.as_ref()
            && namespace_call_can_write_field(method, &node, self.attr)
        {
            return Err(());
        }
        ast::fold::fold_expr_call(self, node)
    }

    fn fold_stmt_aug_assign(
        &mut self,
        mut node: ast::StmtAugAssign,
    ) -> Result<ast::StmtAugAssign, ()> {
        if matches!(node.op, ast::Operator::BitOr)
            && let ast::Expr::Attribute(target) = node.target.as_mut()
            && target.attr.as_str() == "__dict__"
            && self.attr != "__dict__"
            && !mapping_can_write_field(&node.value, self.attr)
        {
            // In-place union keeps the same namespace. Visit both operands
            // for nested writes even when every incoming key is unrelated.
            target.ctx = ExprContext::Load;
        }
        ast::fold::fold_stmt_aug_assign(self, node)
    }

    fn fold_stmt_ann_assign(
        &mut self,
        mut node: ast::StmtAnnAssign,
    ) -> Result<ast::StmtAnnAssign, ()> {
        if node.value.is_none() {
            // An annotation alone does not store to the attribute. Preserve
            // traversal of its expressions without treating the target as a write.
            match node.target.as_mut() {
                ast::Expr::Attribute(target) => target.ctx = ExprContext::Load,
                ast::Expr::Subscript(target) => target.ctx = ExprContext::Load,
                _ => {}
            }
        }
        ast::fold::fold_stmt_ann_assign(self, node)
    }
}

fn builtin_reference(value: &ast::Expr, builtin: &str) -> bool {
    matches!(value, ast::Expr::Name(name) if name.id.as_str() == builtin)
        || matches!(value, ast::Expr::Attribute(attr) if attr.attr.as_str() == builtin
            && matches!(attr.value.as_ref(), ast::Expr::Name(name) if name.id.as_str() == "builtins"))
}

fn instance_namespace(value: &ast::Expr) -> bool {
    match value {
        ast::Expr::Attribute(attr) => attr.attr.as_str() == "__dict__",
        ast::Expr::Call(call) if !call.args.is_empty() || !call.keywords.is_empty() => {
            builtin_reference(&call.func, "vars")
        }
        _ => false,
    }
}

fn mapping_can_write_field(value: &ast::Expr, field: &str) -> bool {
    match value {
        ast::Expr::Dict(dict) => dict
            .keys
            .iter()
            .any(|key| key.as_ref().is_none_or(|key| can_name_field(key, field))),
        _ => true,
    }
}

/// A method call on `vars(obj)` / `obj.__dict__` that can store or remove
/// `field`. Mapping methods that take no key (`clear`, `popitem`) or a mapping
/// we cannot read always can; `update` can unless every key it receives is a
/// literal naming another field. Read-only mapping methods cannot.
fn namespace_call_can_write_field(
    method: &ast::ExprAttribute,
    call: &ast::ExprCall,
    field: &str,
) -> bool {
    let args = if instance_namespace(&method.value) {
        call.args.as_slice()
    } else if builtin_reference(&method.value, "dict")
        && let Some((receiver, args)) = call.args.split_first()
        && instance_namespace(receiver)
    {
        // Unbound methods take the mapping as their first argument.
        args
    } else {
        return false;
    };
    match method.attr.as_str() {
        "get" | "keys" | "values" | "items" | "copy" | "fromkeys" | "__contains__"
        | "__getitem__" | "__len__" | "__iter__" => false,
        "__setitem__" | "__delitem__" | "pop" | "setdefault" => args
            .first()
            .is_none_or(|key| matches!(key, ast::Expr::Starred(_)) || can_name_field(key, field)),
        "update" | "__ior__" => {
            call.keywords.iter().any(|keyword| {
                keyword
                    .arg
                    .as_ref()
                    .is_none_or(|name| name.as_str() == field)
            }) || args.iter().any(|arg| mapping_can_write_field(arg, field))
        }
        // `clear`, `popitem` and anything unrecognised.
        _ => true,
    }
}

fn can_name_field(key: &ast::Expr, field: &str) -> bool {
    match key {
        ast::Expr::Constant(literal) => {
            matches!(&literal.value, ast::Constant::Str(name) if name == field)
        }
        _ => true,
    }
}

fn target_is_written(tail: &[&Tok]) -> bool {
    let next = tail
        .iter()
        .find(|token| !matches!(token, Tok::Rpar | Tok::Rsqb));
    next.is_some_and(|token| binding_operator(token))
        || matches!(next, Some(Tok::Comma))
            && tail
                .iter()
                .take_while(|token| !matches!(token, Tok::Newline | Tok::Semi))
                .any(|token| matches!(token, Tok::Equal))
}

/// The shared exclusion reader compares literal text. New credit is narrower:
/// floats need native rounding and escaped strings need native decoding. Refuse
/// those unresolved values, including values supplied only by a call row.
pub(super) fn condition_literals_supported(
    condition: &str,
    row: &super::boundary::CallRow,
    constants: &[super::module_constants::PythonModuleConstant],
) -> bool {
    literal_tokens_supported(condition, Some((row, constants)))
}

fn literal_tokens_supported(
    source: &str,
    bindings: Option<(
        &super::boundary::CallRow,
        &[super::module_constants::PythonModuleConstant],
    )>,
) -> bool {
    for result in lex(source, Mode::Expression) {
        let Ok((token, range)) = result else {
            return false;
        };
        match token {
            Tok::Float { .. } | Tok::Complex { .. } | Tok::Or | Tok::Not => return false,
            Tok::String { kind, .. }
                if kind.is_any_fstring()
                    || source
                        .get(usize::from(range.start())..usize::from(range.end()))
                        .is_none_or(|text| text.contains('\\')) =>
            {
                return false;
            }
            Tok::Name { name } => {
                if let Some((row, constants)) = bindings
                    && let Some(value) = super::boundary::resolve_operand(&name, row, constants)
                    && !literal_tokens_supported(&value, None)
                {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

#[cfg(test)]
mod prefix_lex_tests;
