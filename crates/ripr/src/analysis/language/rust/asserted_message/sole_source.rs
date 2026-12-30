//! #22889: a test that expects a message only the changed line can produce.
//!
//! crates.io checks its new `return Err(TarballError::PathTooLong(..))` by
//! building an archive, running the public entry point inside a closure and
//! comparing the printed error. No reader follows that call. It need not be
//! followed: when the changed line is the only code that can produce the
//! text, a test that requires the text requires that line to have run, and
//! the old version could not pass it.
//!
//! Every other source has to be ruled out, so each check below refuses what
//! it cannot read. A file outside the index is read from disk for this.

use super::{
    DeclaredVariant, Message, Returned, error_text, macro_name, newlines_before, owner_of,
    returned_message, strings,
};
use crate::analysis::classify::{confidence_score, is_ignored};
use crate::analysis::diff::ChangedFile;
use crate::analysis::facts::TestFact;
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::{parse_clean_expression, parse_clean_source_file_memoized};
use crate::domain::{
    Confidence, ExposureClass, Finding, OracleKind, OracleStrength, Probe, ProbeFamily,
    StageEvidence, StageState,
};
use ra_ap_syntax::ast::{self, HasArgList, HasAttrs, HasGenericArgs, HasName};
use ra_ap_syntax::{AstNode, AstToken, NodeOrToken, SyntaxKind, SyntaxNode, SyntaxToken, TextSize};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Derives that never build a variant by themselves.
const BUILDS_NOTHING: [&str; 13] = [
    "Clone",
    "Copy",
    "Debug",
    "Diagnostic",
    "Display",
    "Eq",
    "Error",
    "Hash",
    "Ord",
    "PartialEq",
    "PartialOrd",
    "Serialize",
    "IntoStaticStr",
];

/// Macros that cannot leave the test early while it still passes.
const RUNS_ON: [&str; 14] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "assert_debug_snapshot",
    "assert_snapshot",
    "assert_str_eq",
    "dbg",
    "debug_assert",
    "debug_assert_eq",
    "eprintln",
    "format",
    "print",
    "println",
    "vec",
];

/// Credits the related test that requires the changed error's message, when
/// the changed line alone can produce it. Returns whether it did.
pub(in crate::analysis::language::rust) fn credit_the_test(
    finding: &mut Finding,
    probe: &Probe,
    index: &RustIndex,
    changed_files: &[ChangedFile],
    unindexed: &Unindexed<'_>,
) -> bool {
    if !unindexed.every_file_is_readable
        || finding.static_limit_kind.is_some()
        || !matches!(
            finding.class,
            ExposureClass::WeaklyExposed
                | ExposureClass::ReachableUnrevealed
                | ExposureClass::PropagationUnknown
        )
        || !matches!(
            probe.family,
            ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
        )
    {
        return false;
    }
    let required = owner_of(probe, index).and_then(|owner| {
        let returned = returned_message(&probe.expression, owner, index)?;
        let source = SoleSource::of(&returned, &owner.file, probe, index, changed_files)?;
        let (at, assertion) =
            finding
                .related_tests
                .iter()
                .enumerate()
                .find_map(|(at, related)| {
                    let test = index
                        .tests()
                        .iter()
                        .find(|test| test.name == related.name && test.file == related.file)?;
                    Some((at, source.required_by(test, index)?))
                })?;
        unindexed
            .hold_no_other(&source, returned.variant.as_ref(), index)
            .then(|| (at, assertion, returned.message.shown()))
    });
    let Some((at, assertion, message)) = required else {
        return false;
    };
    let mut test = finding.related_tests.remove(at);
    let name = test.name.clone();
    test.oracle = Some(assertion.text);
    test.oracle_kind = OracleKind::ExactValue;
    test.oracle_strength = OracleStrength::Strong;
    test.miss = None;
    let line = assertion.line;
    let place = test.file.display().to_string().replace('\\', "/");
    finding.related_tests.insert(0, test);
    let stage = |summary: String| StageEvidence::new(StageState::Yes, Confidence::Medium, summary);
    let ripr = &mut finding.ripr;
    ripr.reach = stage(format!(
        "`{name}` requires the error message \"{message}\", and only this line produces it"
    ));
    ripr.infect = stage(format!(
        "The old version had no code that produces \"{message}\""
    ));
    ripr.propagate = stage(format!(
        "The message reaches the text that `{name}` compares"
    ));
    ripr.reveal.observe = stage(format!("`{name}` ({place}:{line}) compares the message"));
    ripr.reveal.discriminate = stage("Strong oracle found: exact error message".to_string());
    finding.class = ExposureClass::Exposed;
    finding.confidence = confidence_score(
        &ripr.reach,
        &ripr.infect,
        &ripr.propagate,
        &ripr.reveal.observe,
        &ripr.reveal.discriminate,
        &finding.class,
    );
    finding.evidence = [
        &ripr.reach,
        &ripr.infect,
        &ripr.propagate,
        &ripr.reveal.observe,
        &ripr.reveal.discriminate,
    ]
    .into_iter()
    .map(|stage| stage.summary.clone())
    .collect();
    finding.missing.clear();
    finding.stop_reasons.clear();
    finding.activation.missing_discriminators.clear();
    finding.recommended_next_step = None;
    true
}

/// The Rust files of the workspace that this run did not index.
pub(in crate::analysis::language::rust) struct Unindexed<'a> {
    pub(in crate::analysis::language::rust) root: &'a Path,
    pub(in crate::analysis::language::rust) files: &'a [PathBuf],
    pub(in crate::analysis::language::rust) indexed: &'a BTreeSet<&'a PathBuf>,
    /// Generated files, which are never indexed.
    pub(in crate::analysis::language::rust) generated: &'a [PathBuf],
    pub(in crate::analysis::language::rust) every_file_is_readable: bool,
}

impl Unindexed<'_> {
    fn hold_no_other(
        &self,
        source: &SoleSource<'_>,
        variant: Option<&DeclaredVariant>,
        index: &RustIndex,
    ) -> bool {
        self.files
            .iter()
            .filter(|file| !self.indexed.contains(file))
            .chain(self.generated)
            .all(|file| {
                std::fs::read_to_string(self.root.join(file)).is_ok_and(|text| {
                    tokens(&text, source.part, |token| spells(token, source.part))
                        .is_some_and(|found| found.is_empty())
                        && variant.is_none_or(|variant| {
                            tokens(&text, &variant.name, |token| {
                                variant.is_built_at(token, index)
                            })
                            .is_some_and(|found| found.is_empty())
                        })
                })
            })
    }
}

/// A message that one place in the workspace can produce, and that the diff
/// introduced.
struct SoleSource<'a> {
    message: &'a Message,
    /// The longest fixed part, which stands for the message in a search.
    part: &'a str,
    variant: Option<&'a str>,
}

/// The assertion that requires a message.
struct Required {
    line: usize,
    text: String,
}

impl<'a> SoleSource<'a> {
    fn of(
        returned: &'a Returned,
        owner_file: &Path,
        probe: &Probe,
        index: &RustIndex,
        changed_files: &[ChangedFile],
    ) -> Option<Self> {
        let message = &returned.message;
        let part = message.0.iter().max_by_key(|part| part.len())?.as_str();
        // A character that a literal escapes would hide another copy.
        if part.chars().filter(|ch| ch.is_alphanumeric()).count() < super::SHORTEST_MESSAGE
            || part.contains(['\\', '"', '\n', '\t', '{', '}'])
        {
            return None;
        }
        let removed = |text: &str| {
            changed_files
                .iter()
                .flat_map(|file| &file.removed_lines)
                .any(|line| line.text.contains(text))
        };
        if removed(part) {
            return None;
        }
        let spelled = places(index, part, |token| spells(token, part))?;
        let [spelled] = spelled.as_slice() else {
            return None;
        };
        let Some(variant) = &returned.variant else {
            return (spelled.is_at(owner_file, probe.location.line, &probe.expression)
                && is_added(changed_files, spelled.file, spelled.line))
            .then_some(Self {
                message,
                part,
                variant: None,
            });
        };
        if removed(&variant.name) || !variant.is_only_built_by_name(message) {
            return None;
        }
        // An old variant under this text could have been renamed.
        let named = newlines_before(
            &index.files().get(&variant.file)?.source,
            variant.entry.name()?.syntax().text_range().start(),
        ) + 1;
        if spelled.file != variant.file
            || error_text(&variant.entry)?.syntax().text_range().start() != spelled.start
            || (is_added(changed_files, &variant.file, named)
                && !is_added(changed_files, spelled.file, spelled.line))
        {
            return None;
        }
        let built = places(index, &variant.name, |token| {
            variant.is_built_at(token, index)
        })?;
        let [built] = built.as_slice() else {
            return None;
        };
        (built.is_at(owner_file, probe.location.line, &probe.expression)
            && is_added(changed_files, built.file, built.line))
        .then_some(Self {
            message,
            part,
            variant: Some(&variant.name),
        })
    }

    /// The assertion of `test` that passes only when the message was produced.
    fn required_by(&self, test: &TestFact, index: &RustIndex) -> Option<Required> {
        if is_ignored(test)
            || test.generated.is_some()
            // A test that reads a source file finds the text there.
            || test.body.contains(".rs\"")
            || !test.attrs.iter().all(|attribute| runs_plainly(attribute))
            || self
                .variant
                .is_some_and(|variant| holds_word(&test.body, variant))
        {
            return None;
        }
        let facts = index.files().get(&test.file)?;
        if facts.source.contains("macro_rules! assert") || !is_always_compiled(test, &facts.source)
        {
            return None;
        }
        let parsed = parse_clean_source_file_memoized(&test.body)?;
        let tree = parsed.tree();
        let body = tree
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .find(|item| item.name().is_some_and(|name| name.text() == test.name))?
            .body()?;
        // Everything up to the assertion runs whenever the test passes.
        let may_leave = body
            .syntax()
            .descendants()
            .any(|node| ast::ReturnExpr::can_cast(node.kind()));
        if may_leave {
            return None;
        }
        let statements = body.stmt_list()?;
        let mut expected: Option<Expected> = None;
        let mut read = 0usize;
        let mut required = None;
        for statement in statements.syntax().children() {
            if let Some(binding) = ast::LetStmt::cast(statement.clone()) {
                let Some((name, mutable)) = bound_name(&binding) else {
                    continue;
                };
                let value = binding.initializer();
                if !mutable && value.is_some_and(|value| self.is_spelled_by(&value)) {
                    read += 1;
                    let end = binding.syntax().text_range().end();
                    let new = Expected {
                        name,
                        from: end,
                        compared: 0,
                    };
                    // One test may expect the message more than once.
                    if let Some(old) = expected.replace(new)
                        && !old.is_only_compared(&body, end)
                    {
                        return None;
                    }
                } else if expected.as_ref().is_some_and(|old| old.name == name)
                    && let Some(old) = expected.take()
                    && !old.is_only_compared(&body, binding.syntax().text_range().end())
                {
                    return None;
                }
                continue;
            }
            let Some(call) = statement_macro(&statement) else {
                continue;
            };
            let name = macro_name(&call)?;
            if !RUNS_ON.contains(&name.as_str()) {
                return None;
            }
            let Some((compared, against)) = comparison(&name, &call) else {
                continue;
            };
            let is_expected = |side: &ast::Expr| {
                expected
                    .as_ref()
                    .is_some_and(|text| plain_name(side).is_some_and(|name| name == text.name))
            };
            let sides = compared.iter().filter(|side| is_expected(side)).count();
            let holds = |side: &ast::Expr| self.is_spelled_by(side) || is_expected(side);
            read += compared
                .iter()
                .filter(|side| self.is_spelled_by(side))
                .count();
            let of_run = |side: &ast::Expr| {
                side.syntax().descendants().any(|node| {
                    ast::CallExpr::can_cast(node.kind())
                        || ast::MethodCallExpr::can_cast(node.kind())
                        || ast::PathExpr::can_cast(node.kind())
                })
            };
            let requires = match against {
                Some(run) => compared.iter().any(holds) && of_run(&run),
                None => match compared.as_slice() {
                    [left, right] => {
                        (holds(left) && !holds(right) && of_run(right))
                            || (holds(right) && !holds(left) && of_run(left))
                    }
                    _ => false,
                },
            };
            if let Some(text) = expected.as_mut() {
                text.compared += sides;
            }
            if requires && required.is_none() {
                required = Some(Required {
                    line: test.start_line
                        + newlines_before(&test.body, call.syntax().text_range().start()),
                    text: call.syntax().text().to_string(),
                });
            }
        }
        // A copy of the text used in any other way could be what is compared.
        let copies = strings(tree.syntax())
            .filter(|text| text.value().is_ok_and(|value| value.contains(self.part)))
            .count();
        let end = body.syntax().text_range().end();
        let only_compared = expected.is_none_or(|text| text.is_only_compared(&body, end));
        required.filter(|_| copies == read && only_compared)
    }

    /// Whether `value` is a text the test writes that holds the message with
    /// something in place of its last value.
    fn is_spelled_by(&self, value: &ast::Expr) -> bool {
        let Some(text) = written_text(value) else {
            return false;
        };
        let Some((first, rest)) = self.message.0.split_first() else {
            return false;
        };
        self.message.is_held_by(&text)
            && text.find(first.as_str()).is_some_and(|at| {
                let line = text[at + first.len()..].lines().next().unwrap_or_default();
                let fixed: usize = rest.iter().map(String::len).sum();
                rest.is_empty() || line.trim_end_matches(['"', '\'', ')']).len() > fixed
            })
    }
}

/// A local that holds the expected text.
struct Expected {
    name: String,
    /// Where its `let` ends.
    from: TextSize,
    /// How many assertions compare it.
    compared: usize,
}

impl Expected {
    /// Whether the assertions are all that uses the local up to `to`, where a
    /// second `let` of the name may end.
    fn is_only_compared(&self, body: &ast::BlockExpr, to: TextSize) -> bool {
        let shown = format!("{{{}", self.name);
        let uses = body
            .syntax()
            .descendants_with_tokens()
            .filter_map(NodeOrToken::into_token)
            .filter(|token| (self.from..to).contains(&token.text_range().start()))
            .filter(|token| match token.kind() {
                SyntaxKind::IDENT => {
                    token.text() == self.name
                        && !token.parent().is_some_and(|name| {
                            name.ancestors()
                                .find_map(ast::LetStmt::cast)
                                .is_some_and(|binding| {
                                    binding.syntax().text_range().end() == to
                                        && binding
                                            .pat()
                                            .is_some_and(|pat| pat.syntax() == &name_pattern(&name))
                                })
                        })
                }
                SyntaxKind::STRING => token.text().contains(&shown),
                _ => false,
            })
            .count();
        uses == self.compared
    }
}

/// The pattern that `name` is the whole of.
fn name_pattern(name: &SyntaxNode) -> SyntaxNode {
    name.parent().unwrap_or_else(|| name.clone())
}

impl DeclaredVariant {
    /// Whether naming the variant is the only way to build it, and its message
    /// shows each of its values.
    fn is_only_built_by_name(&self, message: &Message) -> bool {
        let values = match self.entry.field_list() {
            None => 0,
            Some(ast::FieldList::TupleFieldList(fields)) => fields.fields().count(),
            Some(ast::FieldList::RecordFieldList(fields)) => fields.fields().count(),
        };
        let converts = self
            .entry
            .syntax()
            .descendants()
            .filter_map(ast::Attr::cast)
            .any(|attribute| {
                !attribute
                    .simple_name()
                    .is_some_and(|name| name == "error" || name == "doc")
            });
        let derives_only_readers = self.item.attrs().all(|attribute| {
            let text = attribute.syntax().text().to_string();
            match attribute.simple_name().as_deref() {
                Some("doc" | "non_exhaustive" | "must_use") => true,
                Some("derive") => text
                    .split_once('(')
                    .and_then(|(_, list)| list.rsplit_once(')'))
                    .is_some_and(|(list, _)| {
                        list.split(',')
                            .map(|name| name.rsplit("::").next().unwrap_or(name).trim())
                            .all(|name| name.is_empty() || BUILDS_NOTHING.contains(&name))
                    }),
                _ => false,
            }
        });
        values < message.0.len() && !converts && derives_only_readers
    }

    fn is_built_at(&self, token: &SyntaxToken, index: &RustIndex) -> bool {
        token.kind() == SyntaxKind::IDENT
            && token.text() == self.name
            && !self.is_not_built_at(token, index)
    }

    /// Whether `token` spells the variant without building it: its own
    /// declaration, a pattern, or a variant of another enum.
    fn is_not_built_at(&self, token: &SyntaxToken, index: &RustIndex) -> bool {
        let Some(parent) = token.parent() else {
            return false;
        };
        if parent
            .ancestors()
            .any(|node| ast::Pat::can_cast(node.kind()) && !ast::MacroPat::can_cast(node.kind()))
        {
            return true;
        }
        if let Some(entry) = parent.parent().and_then(ast::Variant::cast)
            && ast::Name::can_cast(parent.kind())
        {
            let item = entry
                .syntax()
                .ancestors()
                .find_map(ast::Enum::cast)
                .and_then(|item| item.name());
            return item.is_some_and(|name| {
                name.text() != self.type_name || entry.syntax() == self.entry.syntax()
            });
        }
        let qualifier = parent
            .ancestors()
            .find_map(ast::Path::cast)
            .and_then(|path| path.qualifier())
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .map(|name| name.text().to_string());
        qualifier.is_some_and(|other| {
            other != self.type_name
                && other != "Self"
                && index
                    .files()
                    .values()
                    .any(|facts| facts.source.contains(&format!("enum {other} ")))
                && !index
                    .files()
                    .values()
                    .any(|facts| facts.source.contains(&format!(" as {other}")))
        })
    }
}

/// A token outside every test function.
struct Place<'a> {
    file: &'a Path,
    line: usize,
    start: TextSize,
}

impl Place<'_> {
    /// Whether the place lies in the changed expression, which starts on
    /// `line` of `file`.
    fn is_at(&self, file: &Path, line: usize, expression: &str) -> bool {
        let last = line + expression.trim().matches('\n').count();
        self.file == file && (line..=last).contains(&self.line)
    }
}

/// Every token outside the test functions that `wanted` selects, or `None`
/// when a file that holds `text` cannot be read.
fn places<'a>(
    index: &'a RustIndex,
    text: &str,
    wanted: impl Fn(&SyntaxToken) -> bool,
) -> Option<Vec<Place<'a>>> {
    let mut places = Vec::new();
    for (file, facts) in index.files().iter() {
        for token in tokens(&facts.source, text, &wanted)? {
            let start = token.text_range().start();
            let line = newlines_before(&facts.source, start) + 1;
            if !facts
                .tests
                .iter()
                .any(|test| (test.start_line..=test.end_line).contains(&line))
            {
                places.push(Place { file, line, start });
            }
        }
    }
    Some(places)
}

/// The tokens of `source` that `wanted` selects, or `None` when `source`
/// holds `text` and does not parse.
fn tokens(
    source: &str,
    text: &str,
    wanted: impl Fn(&SyntaxToken) -> bool,
) -> Option<Vec<SyntaxToken>> {
    if !source.contains(text) && !with_joined_lines(source).contains(text) {
        return Some(Vec::new());
    }
    Some(
        parse_clean_source_file_memoized(source)?
            .tree()
            .syntax()
            .descendants_with_tokens()
            .filter_map(NodeOrToken::into_token)
            .filter(wanted)
            .collect(),
    )
}

/// `source` with each text that continues on the next line written as one.
fn with_joined_lines(source: &str) -> Cow<'_, str> {
    let mut parts = source.split("\\\n");
    let first = parts.next().unwrap_or_default();
    if first.len() == source.len() {
        return Cow::Borrowed(source);
    }
    let mut joined = first.to_string();
    for part in parts {
        joined.push_str(part.trim_start());
    }
    Cow::Owned(joined)
}

fn spells(token: &SyntaxToken, part: &str) -> bool {
    ast::String::cast(token.clone())
        .is_some_and(|text| text.value().is_ok_and(|value| value.contains(part)))
}

fn is_added(changed_files: &[ChangedFile], file: &Path, line: usize) -> bool {
    changed_files.iter().any(|changed| {
        changed.path == file && changed.added_lines.iter().any(|added| added.line == line)
    })
}

fn holds_word(text: &str, word: &str) -> bool {
    let joins = |ch: char| ch.is_alphanumeric() || ch == '_';
    text.match_indices(word).any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(joins)
            && !text[at + word.len()..].chars().next().is_some_and(joins)
    })
}

/// Whether the attribute is a plain test attribute or a comment.
fn runs_plainly(attribute: &str) -> bool {
    let text: String = attribute.chars().filter(|ch| !ch.is_whitespace()).collect();
    text == "#[test]"
        || text == "#[tokio::test]"
        || text.starts_with("#[tokio::test(")
        || text == "#[async_std::test]"
        || text.starts_with("///")
        || text.starts_with("#[doc")
}

/// Whether no `cfg` but `cfg(test)` stands over the test in its own file.
fn is_always_compiled(test: &TestFact, source: &str) -> bool {
    let Some(parsed) = parse_clean_source_file_memoized(source) else {
        return false;
    };
    let tree = parsed.tree();
    let Some(function) = tree
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .find(|item| {
            let first = newlines_before(source, item.syntax().text_range().start()) + 1;
            let last = newlines_before(source, item.syntax().text_range().end()) + 1;
            item.name().is_some_and(|name| name.text() == test.name)
                && (first..=last).contains(&test.start_line)
        })
    else {
        return false;
    };
    function
        .syntax()
        .ancestors()
        .flat_map(|node| node.children().filter_map(ast::Attr::cast))
        .filter(|attribute| {
            attribute
                .simple_name()
                .is_none_or(|name| name.starts_with("cfg"))
        })
        .all(|attribute| {
            let text = attribute.syntax().text().to_string();
            text == "#[cfg(test)]" || text.starts_with("#[tokio::") || text.starts_with("#[async_")
        })
}

/// The name a plain `let` binds, and whether it is `mut`.
fn bound_name(binding: &ast::LetStmt) -> Option<(String, bool)> {
    let ast::Pat::IdentPat(pattern) = binding.pat()? else {
        return None;
    };
    Some((
        pattern.name()?.text().to_string(),
        pattern.mut_token().is_some(),
    ))
}

fn statement_macro(statement: &SyntaxNode) -> Option<ast::MacroCall> {
    if let Some(call) = ast::MacroCall::cast(statement.clone()) {
        return Some(call);
    }
    let expression = match ast::ExprStmt::cast(statement.clone()) {
        Some(statement) => statement.expr()?,
        None => ast::Expr::cast(statement.clone())?,
    };
    match expression {
        ast::Expr::MacroExpr(call) => call.macro_call(),
        _ => None,
    }
}

/// The operands an assertion compares. For `assert!(run.contains(text))` they
/// are the text, and the run stands beside them.
fn comparison(name: &str, call: &ast::MacroCall) -> Option<(Vec<ast::Expr>, Option<ast::Expr>)> {
    let arguments = arguments(&call.token_tree()?);
    let read = |text: &String| parse_clean_expression(text.trim());
    match (name, arguments.as_slice()) {
        ("assert_eq" | "assert_str_eq", [left, right, ..]) => {
            Some((vec![read(left)?, read(right)?], None))
        }
        ("assert_snapshot", [run, snapshot]) => Some((
            vec![read(&snapshot.trim().strip_prefix('@')?.to_string())?],
            Some(read(run)?),
        )),
        ("assert", [condition, ..]) => {
            let ast::Expr::MethodCallExpr(check) = read(condition)? else {
                return None;
            };
            if !matches!(
                check.name_ref()?.text().to_string().as_str(),
                "contains" | "starts_with" | "ends_with"
            ) || check.generic_arg_list().is_some()
            {
                return None;
            }
            let mut texts = check.arg_list()?.args();
            let text = texts.next()?;
            texts
                .next()
                .is_none()
                .then_some((vec![text], Some(check.receiver()?)))
        }
        _ => None,
    }
}

/// The arguments of a macro call, split at its own commas.
fn arguments(tokens: &ast::TokenTree) -> Vec<String> {
    let mut arguments = vec![String::new()];
    let children: Vec<_> = tokens.syntax().children_with_tokens().collect();
    let inner = children
        .get(1..children.len().saturating_sub(1))
        .unwrap_or_default();
    for child in inner {
        if child.kind() == SyntaxKind::COMMA {
            arguments.push(String::new());
        } else if let Some(last) = arguments.last_mut() {
            last.push_str(&child.to_string());
        }
    }
    arguments.retain(|argument| !argument.trim().is_empty());
    arguments
}

fn plain_name(value: &ast::Expr) -> Option<String> {
    match value {
        ast::Expr::RefExpr(borrowed) => plain_name(&borrowed.expr()?),
        ast::Expr::PathExpr(path) => Some(path.path()?.as_single_name_ref()?.text().to_string()),
        _ => None,
    }
}

/// The text of an expression that is nothing but a text the test writes.
fn written_text(value: &ast::Expr) -> Option<String> {
    match value {
        ast::Expr::Literal(literal) => match literal.kind() {
            ast::LiteralKind::String(text) => Some(text.value().ok()?.into_owned()),
            _ => None,
        },
        ast::Expr::RefExpr(borrowed) => written_text(&borrowed.expr()?),
        ast::Expr::MethodCallExpr(call)
            if matches!(
                call.name_ref()?.text().to_string().as_str(),
                "into" | "to_string" | "to_owned" | "as_str"
            ) =>
        {
            written_text(&call.receiver()?)
        }
        ast::Expr::CallExpr(call)
            if matches!(
                call.expr()?.syntax().text().to_string().as_str(),
                "String::from" | "Some" | "Err"
            ) =>
        {
            written_text(&super::only_argument(call)?)
        }
        ast::Expr::MacroExpr(call) => {
            let call = call.macro_call()?;
            if macro_name(&call)? != "format" {
                return None;
            }
            let text = super::leading_string(&call.token_tree()?)?;
            Some(text.value().ok()?.into_owned())
        }
        _ => None,
    }
}
