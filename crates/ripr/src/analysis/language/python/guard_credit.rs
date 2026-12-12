//! Credit-side prefix safety. Native tokens keep comments, escaped strings and
//! multiline strings from hiding executable escapes or inventing new ones.

use super::PythonOwner;
use super::source_utils::SourceText;
use rustpython_parser::ast::{self, ExprContext, Fold, Ranged};
use rustpython_parser::text_size::TextRange;
use rustpython_parser::{Mode, Tok, lexer::lex};
use std::path::Path;
use std::rc::Rc;

/// Keep the native tokens across owners, and the guard summary across
/// consecutive changed lines in one owner (#16443).
struct LexedSource {
    source: String,
    /// Byte offset of the start of every physical line.
    line_starts: Rc<[usize]>,
    /// Every token the lexer produced before its first error, with its
    /// range and the 1-indexed line of its start.
    tokens: Vec<(Tok, TextRange, usize)>,
    /// Whether the lexer stopped on an error after `tokens`.
    errored: bool,
    prefix: Option<Rc<GuardPrefix>>,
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
            prefix: None,
        }
    }
}

thread_local! {
    static LAST_LEXED: std::cell::RefCell<Option<LexedSource>> = const { std::cell::RefCell::new(None) };
    #[cfg(test)]
    pub(super) static PREFIX_LEXES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    #[cfg(test)]
    pub(super) static BINDING_TOKENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Source facts shared by adjacent guarded writes in one owner. A byte end
/// belongs to the token's starting physical line, even for a multiline string.
pub(super) struct GuardPrefix {
    owner_start: usize,
    owner_end: usize,
    parameters: Vec<String>,
    pub(super) body_start: usize,
    pub(super) starts: Rc<[usize]>,
    pub(super) ends: Vec<Option<usize>>,
    eligible: Vec<bool>,
}

/// The cut remains the queried physical line: only earlier lines can block
/// credit through their statements, while a semicolon on this line vetoes it.
pub(super) fn safe_prefix(
    owner: &PythonOwner,
    source: &str,
    changed_index: usize,
) -> Option<Rc<GuardPrefix>> {
    LAST_LEXED.with_borrow_mut(|last| {
        let lexed = match last {
            Some(lexed) if lexed.source == source => lexed,
            _ => last.insert(LexedSource::new(source)),
        };
        lexed.line_starts.get(changed_index)?;
        if let Some(prefix) = &lexed.prefix
            && prefix.eligible.len() > changed_index
            && prefix.owner_start == owner.start_line
            && prefix.owner_end == owner.end_line
            && prefix
                .parameters
                .iter()
                .eq(owner.parameters.iter().map(|p| &p.name))
        {
            return prefix.eligible[changed_index].then(|| Rc::clone(prefix));
        }
        let limit = owner.end_line.max(changed_index + 1);
        let prefix = Rc::new(GuardPrefix::read(owner, lexed, limit));
        let eligible = prefix.eligible[changed_index];
        lexed.prefix = Some(Rc::clone(&prefix));
        eligible.then_some(prefix)
    })
}

impl GuardPrefix {
    fn read(owner: &PythonOwner, lexed: &LexedSource, limit: usize) -> Self {
        let source = &lexed.source;
        let starts = Rc::clone(&lexed.line_starts);
        // An annotated parameter on a continuation line belongs to the
        // def header, not a body statement that writes it (#15292).
        let body_start = super::guard_activation::owner_body_start(source, owner);
        let body_offset = starts.get(body_start).copied();
        let line_count = starts.len().min(limit);
        let mut ends = vec![None; line_count];
        let mut eligible = vec![body_offset.is_some(); line_count];
        let mut bindings = BindingPrefix::default();
        let mut next_line = 0usize;
        let mut blocked = false;
        let replay = lexed
            .tokens
            .iter()
            .map(Ok)
            .chain(lexed.errored.then_some(Err(())));
        for result in replay {
            let Ok((token, range, token_line)) = result else {
                // The old prefix read stops on the first successful token
                // *after* the queried line. A failure before that lookahead
                // also refuses the last successfully lexed physical line.
                eligible[next_line.saturating_sub(1)..].fill(false);
                break;
            };
            let start = usize::from(range.start());
            let line = token_line - 1;
            // A successful lookahead beyond the owner completes its final cut.
            if line >= line_count {
                break;
            }
            if line >= next_line {
                if blocked {
                    eligible[next_line..].fill(false);
                    break;
                }
                // Delimited statements were already decided. Inside an open
                // multiline statement, only tokens visible at this cut count.
                if bindings.blocks_cut() {
                    eligible[next_line..=line].fill(false);
                }
                next_line = line + 1;
            }
            if matches!(token, Tok::Semi) {
                eligible[line] = false;
            }
            if body_offset.is_none_or(|offset| start < offset) || blocked {
                continue;
            }
            if !matches!(
                token,
                Tok::Newline | Tok::Indent | Tok::Dedent | Tok::EndOfFile
            ) {
                if prefix_blocker(token, *range, source) {
                    blocked = true;
                    continue;
                }
                let line_end = starts.get(line + 1).copied().unwrap_or(source.len());
                ends[line] = Some(usize::from(range.end()).min(line_end));
            }
            if matches!(token, Tok::Newline | Tok::Semi) {
                blocked = bindings.blocks_cut();
                bindings = BindingPrefix::default();
            } else {
                bindings.push(token, owner);
                blocked = bindings.blocked;
            }
        }
        if blocked || bindings.blocks_cut() {
            eligible[next_line..].fill(false);
        }
        Self {
            owner_start: owner.start_line,
            owner_end: owner.end_line,
            parameters: owner.parameters.iter().map(|p| p.name.clone()).collect(),
            body_start,
            starts,
            ends,
            eligible,
        }
    }
}

fn prefix_blocker(token: &Tok, range: TextRange, source: &str) -> bool {
    let start = usize::from(range.start());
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
        | Tok::Match => true,
        // Formatted strings contain executable expressions; their token
        // does not expose the embedded calls or binding targets.
        Tok::String { kind, .. } if kind.is_any_fstring() => true,
        // Python normalizes identifiers with NFKC. Refuse unreadable
        // spellings instead of confusing a distinct spelling with a name.
        Tok::Name { name }
            if !source
                .get(start..usize::from(range.end()))
                .is_some_and(str::is_ascii)
                || matches!(name.as_str(), "exit" | "quit" | "_exit") =>
        {
            true
        }
        _ => false,
    }
}

/// Binding evidence in the current logical statement. An incomplete `for
/// x` can still become `for x.field` on the next physical line, so keep a
/// just-read receiver separate from writes already proved by later tokens.
#[derive(Default)]
struct BindingPrefix {
    blocked: bool,
    declaration: bool,
    nested_header: bool,
    after_definition: bool,
    after_dot: bool,
    loop_target: bool,
    depth: usize,
    receiver: Option<PendingReceiver>,
    /// Closing parentheses/brackets may precede a target's operator or comma.
    target: bool,
    /// A comma after a receiver permits a tuple write if '=' follows before
    /// the logical newline or semicolon.
    tuple_target: bool,
}

struct PendingReceiver {
    binding: bool,
    declaration: bool,
    nested_parameter: bool,
}

impl BindingPrefix {
    fn blocks_cut(&self) -> bool {
        self.blocked
            || self
                .receiver
                .as_ref()
                .is_some_and(|r| r.binding && !r.nested_parameter)
    }

    fn push(&mut self, token: &Tok, owner: &PythonOwner) {
        #[cfg(test)]
        BINDING_TOKENS.with(|count| count.set(count.get() + 1));
        if let Some(receiver) = self.receiver.take()
            && (receiver.declaration || !matches!(token, Tok::Dot))
            && (!receiver.nested_parameter || matches!(token, Tok::ColonEqual))
        {
            self.blocked |= receiver.binding;
            self.target = true;
        }
        if self.target && !matches!(token, Tok::Rpar | Tok::Rsqb) {
            self.blocked |= binding_operator(token);
            self.tuple_target |= matches!(token, Tok::Comma);
            self.target = false;
        }
        self.blocked |= self.tuple_target && matches!(token, Tok::Equal);
        if let Tok::Name { name } = token
            && !self.after_dot
            && (matches!(name.as_str(), "self" | "cls")
                || owner
                    .parameters
                    .iter()
                    .any(|parameter| parameter.name == *name))
        {
            self.receiver = Some(PendingReceiver {
                binding: self.declaration || self.after_definition || self.loop_target,
                declaration: self.declaration,
                nested_parameter: self.nested_header && !self.after_definition,
            });
        }
        self.declaration |= matches!(token, Tok::Import | Tok::From | Tok::Del);
        self.nested_header |= matches!(token, Tok::Def | Tok::Class);
        self.after_definition = matches!(token, Tok::Def | Tok::Class | Tok::As);
        self.after_dot = matches!(token, Tok::Dot);
        // A membership test within a subscript does not end a for target.
        match token {
            Tok::For => self.loop_target = true,
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => self.depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => self.depth = self.depth.saturating_sub(1),
            Tok::In if self.depth == 0 => self.loop_target = false,
            _ => {}
        }
    }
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
                if !name.is_ascii() || matches!(name.as_str(), "setattr" | "delattr") =>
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
            && node.attr.as_str() == self.attr
            && matches!(node.ctx, ExprContext::Store | ExprContext::Del)
        {
            return Err(());
        }
        ast::fold::fold_expr_attribute(self, node)
    }

    fn fold_stmt_ann_assign(
        &mut self,
        mut node: ast::StmtAnnAssign,
    ) -> Result<ast::StmtAnnAssign, ()> {
        if node.value.is_none() {
            // An annotation alone does not store to the attribute. Preserve
            // traversal of its expressions without treating the target as a write.
            if let ast::Expr::Attribute(target) = node.target.as_mut() {
                target.ctx = ExprContext::Load;
            }
        }
        ast::fold::fold_stmt_ann_assign(self, node)
    }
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
