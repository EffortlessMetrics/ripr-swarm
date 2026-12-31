//! A loop above the changed line that can leave the owner first (#21365).
//!
//! `for (let i = 2; i < a; i++) { if (a % i === 0) return 400; }` above
//! `return a > 25 ? 900 : 400;` ends `f(10)` before the conditional runs, so
//! an argument that selects a changed arm does not show that the arm runs. An
//! assertion rules such an exit out only when it pins a value the exit cannot
//! give: `expect(f(11)).toBe(900)` passes on no call that left with `400`.
//! What a loop finds often leaves right after it (`hit = true; break; }` then
//! `if (hit) return 400;`), so every exit between the first loop and the line
//! counts, not only those inside the loop.

use super::*;

/// Wrappers that let an owner's recorded source parse as a program: a
/// function or arrow declaration as-is, a class member inside a class body.
const WRAPPERS: [(&str, &str); 2] = [("", ""), ("class __ripr_owner__ {\n", "\n}")];

/// One `return` or `throw` above the changed line and the value it gives, as
/// written.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LoopExit {
    thrown: bool,
    value: String,
}

/// The exits above a changed line, from the first loop on.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LoopExits {
    Read(Vec<LoopExit>),
    /// The owner's loops could not be read, so any call may leave in one.
    Unread,
}

impl LoopExits {
    /// Whether a call whose assertion pins `expected` may have left the owner
    /// inside a loop. `None` is an assertion that pins no plain value.
    pub(crate) fn may_give(&self, expected: Option<&str>) -> bool {
        match self {
            Self::Unread => true,
            Self::Read(exits) => exits
                .iter()
                .any(|exit| !expected.is_some_and(|expected| never_equal(&exit.value, expected))),
        }
    }
}

/// The exits above `line_text` in `owner`, from the first loop on. A line that
/// stands more than once counts from its last copy, and a line that is not
/// found counts from the owner's end, so no exit above it is missed.
pub(crate) fn ts_loop_exits_before(owner: &TypeScriptOwner, line_text: &str) -> LoopExits {
    let Some(source) = owner.source_text.as_deref() else {
        return LoopExits::Unread;
    };
    let line = line_text.trim();
    let end = if line.is_empty() {
        source.len()
    } else {
        source.rfind(line).unwrap_or(source.len())
    };
    // Where the line cannot be placed for certain, no label is known to end
    // before it.
    let placed = !line.is_empty() && source.matches(line).count() == 1;
    // Words in literals and comments only cost a parse here.
    let names = |words: &[&str]| {
        words
            .iter()
            .any(|word| !identifier_offsets(&source[..end], word).is_empty())
    };
    if !names(&["for", "while", "do"]) || !names(&["return", "throw", "break", "continue"]) {
        return LoopExits::Read(Vec::new());
    }
    for (prefix, suffix) in WRAPPERS {
        let wrapped = format!("{prefix}{source}{suffix}");
        let limit = prefix.len() + end;
        let read = parse_on_worker(&owner.file, &wrapped, move |file, text, allocator| {
            let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut reader = ExitReader {
                source: text,
                limit,
                placed,
                labels: Vec::new(),
                loops: false,
                jumps: false,
                catches: false,
                exits: Vec::new(),
            };
            oxc_ast_visit::Visit::visit_program(&mut reader, &parsed.program);
            // A `catch` can turn a thrown error into any result, and a jump
            // to a label can pass over the changed line.
            Some(
                if reader.jumps || (reader.catches && reader.exits.iter().any(|exit| exit.thrown)) {
                    LoopExits::Unread
                } else {
                    LoopExits::Read(reader.exits)
                },
            )
        });
        if let Ok(Some(exits)) = read {
            return exits;
        }
    }
    LoopExits::Unread
}

struct ExitReader<'s> {
    source: &'s str,
    /// Only exits that start before this offset stand above the changed line.
    limit: usize,
    /// A loop has started above the node being read.
    loops: bool,
    /// The changed line stands once in the owner, at `limit`.
    placed: bool,
    /// The labelled statements being read, with the offset each ends at.
    labels: Vec<(String, u32)>,
    /// A `break` or `continue` that counts names a label whose statement holds
    /// the changed line. One that ends above the line leads on to it.
    jumps: bool,
    catches: bool,
    exits: Vec<LoopExit>,
}

impl ExitReader<'_> {
    /// Nodes are visited in source order, so a loop already seen stands
    /// before `start`.
    fn counts(&self, start: u32) -> bool {
        self.loops && (start as usize) < self.limit
    }

    fn jump(&mut self, start: u32, label: Option<&str>) {
        let Some(label) = label.filter(|_| self.counts(start)) else {
            return;
        };
        let ends_above = self.placed
            && self
                .labels
                .iter()
                .rev()
                .find(|(name, _)| name == label)
                .is_some_and(|(_, end)| (*end as usize) <= self.limit);
        self.jumps |= !ends_above;
    }

    fn exit(&mut self, thrown: bool, start: u32, value: Option<oxc_span::Span>) {
        if !self.counts(start) {
            return;
        }
        let text = value.map_or(Some("undefined"), |span| {
            self.source.get(span.start as usize..span.end as usize)
        });
        self.exits.push(LoopExit {
            thrown,
            value: text.unwrap_or_default().to_string(),
        });
    }
}

fn is_loop(kind: &oxc_ast::ast_kind::AstKind<'_>) -> bool {
    use oxc_ast::ast_kind::AstKind;
    matches!(
        kind,
        AstKind::ForStatement(_)
            | AstKind::ForInStatement(_)
            | AstKind::ForOfStatement(_)
            | AstKind::WhileStatement(_)
            | AstKind::DoWhileStatement(_)
    )
}

impl<'a> oxc_ast_visit::Visit<'a> for ExitReader<'_> {
    fn enter_node(&mut self, kind: oxc_ast::ast_kind::AstKind<'a>) {
        use oxc_ast::ast_kind::AstKind;
        use oxc_span::GetSpan;
        match kind {
            AstKind::ReturnStatement(statement) => self.exit(
                false,
                statement.span.start,
                statement.argument.as_ref().map(GetSpan::span),
            ),
            AstKind::ThrowStatement(statement) => {
                self.exit(true, statement.span.start, Some(statement.argument.span()));
            }
            AstKind::CatchClause(_) => self.catches = true,
            AstKind::LabeledStatement(labelled) => self
                .labels
                .push((labelled.label.name.to_string(), labelled.span.end)),
            AstKind::BreakStatement(jump) => self.jump(
                jump.span.start,
                jump.label.as_ref().map(|label| label.name.as_str()),
            ),
            AstKind::ContinueStatement(jump) => self.jump(
                jump.span.start,
                jump.label.as_ref().map(|label| label.name.as_str()),
            ),
            _ if is_loop(&kind) => self.loops = true,
            _ => {}
        }
    }

    fn leave_node(&mut self, kind: oxc_ast::ast_kind::AstKind<'a>) {
        if matches!(kind, oxc_ast::ast_kind::AstKind::LabeledStatement(_)) {
            self.labels.pop();
        }
    }
}
