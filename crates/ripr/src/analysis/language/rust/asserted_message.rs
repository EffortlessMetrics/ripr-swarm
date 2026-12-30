//! A test that already expects the printed message of the changed error.
//!
//! `assert_eq!(err.to_string(), "path is empty")` names neither the function
//! nor the variant that `return Err(E::Empty)` returns, so the advice on that
//! line asks for a check the test already makes (#22620). This module reads the
//! message of the returned error and finds a related test that holds it whole.
//! It changes the advice only, because another path may return the same
//! message (RIPR-SPEC-0259). Where no other code can, [`sole_source`] credits
//! the test (#22889).

pub(super) mod sole_source;

use crate::analysis::classify::is_ignored;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionContainer, TestFact};
use crate::analysis::rust_index::{FunctionSummary, RustIndex};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::domain::{ExposureClass, Finding, Probe, ProbeFamily};
use ra_ap_syntax::ast::{self, HasArgList, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, AstToken, SourceFile, SyntaxNode, SyntaxToken, TextSize};
use std::path::PathBuf;

/// Advice that asks for a check of the error, which the test may already make.
/// Any other step says something more exact and stays.
const ASKS_FOR_THE_CHECK: [&str; 7] = [
    "Trace the changed value to its output",
    "Assert the exact error variant",
    "Assert the exact error the change returns",
    "Add a test input that reaches the changed error path",
    "Establish that the test is collected",
    "Replace broad assertions with exact equality",
    "The indexed related tests do not establish a call",
];

/// Advice that names an exact assertion and asks for an input that runs the
/// changed error, which the message in that assertion may already show.
const ASKS_FOR_THE_INPUT: &str = "Add a test input that executes the changed error arm";

fn asks_for_what_the_test_may_do(step: &str) -> bool {
    step.contains(ASKS_FOR_THE_INPUT) || ASKS_FOR_THE_CHECK.iter().any(|ask| step.starts_with(ask))
}

/// Fewer letters and digits than this say too little to tell errors apart.
const SHORTEST_MESSAGE: usize = 8;

/// The fixed parts of a message, with a value of any text between them.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Message(Vec<String>);

impl Message {
    fn literal(text: String) -> Self {
        Self(vec![text])
    }

    /// Reads a format string. `{{` and `}}` are plain braces.
    fn template(text: &str) -> Option<Self> {
        let mut parts = vec![String::new()];
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                '{' | '}' if chars.peek() == Some(&ch) => {
                    chars.next();
                    parts.last_mut()?.push(ch);
                }
                '{' => {
                    chars.by_ref().find(|ch| *ch == '}')?;
                    parts.push(String::new());
                }
                '}' => return None,
                _ => parts.last_mut()?.push(ch),
            }
        }
        Some(Self(parts))
    }

    fn fixed_len(&self) -> usize {
        self.0
            .iter()
            .flat_map(|part| part.chars())
            .filter(|ch| ch.is_alphanumeric())
            .count()
    }

    fn shown(&self) -> String {
        self.0.join("..")
    }

    /// Whether `text` holds the whole message, alone or as one line or one
    /// `label: message` entry of a longer text.
    fn is_held_by(&self, text: &str) -> bool {
        let Some((first, rest)) = self.0.split_first() else {
            return false;
        };
        if first.trim().is_empty() {
            return false;
        }
        text.match_indices(first.as_str()).any(|(at, _)| {
            let before = text[..at].trim_end_matches(' ');
            let starts = before.is_empty() || before.ends_with(['\n', ':', '"', '\'', '(']);
            starts && Self::rest_follows(rest, &text[at + first.len()..])
        })
    }

    fn rest_follows(rest: &[String], text: &str) -> bool {
        let line = text.lines().next().unwrap_or_default();
        let Some((last, middle)) = rest.split_last() else {
            return line.is_empty() || line.starts_with(['"', '\'', ')']);
        };
        let mut line = line;
        for part in middle {
            let Some(at) = line.find(part.as_str()) else {
                return false;
            };
            line = &line[at + part.len()..];
        }
        last.is_empty()
            || line.match_indices(last.as_str()).any(|(at, _)| {
                let after = &line[at + last.len()..];
                after.is_empty() || after.starts_with(['"', '\'', ')'])
            })
    }
}

/// The message the changed line's error prints.
struct Returned {
    message: Message,
    /// The variant whose message it is, when only this variant of its type
    /// prints it. A literal may be spelled in other functions as well.
    variant: Option<DeclaredVariant>,
}

/// A variant with an `#[error("..")]` text, where its enum declares it.
struct DeclaredVariant {
    type_name: String,
    name: String,
    file: PathBuf,
    item: ast::Enum,
    entry: ast::Variant,
}

/// Names a related test that expects the message of the changed error. Returns
/// whether the advice changed.
pub(super) fn point_at_the_test(finding: &mut Finding, probe: &Probe, index: &RustIndex) -> bool {
    if finding.static_limit_kind.is_some()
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
        || finding.related_tests.is_empty()
        || !finding
            .recommended_next_step
            .as_deref()
            .is_some_and(asks_for_what_the_test_may_do)
    {
        return false;
    }
    let Some(owner) = owner_of(probe, index) else {
        return false;
    };
    let Some(returned) = returned_message(&probe.expression, owner, index) else {
        return false;
    };
    let expecting = finding.related_tests.iter().find_map(|related| {
        // Any function may spell the same literal, so the test must reach this
        // one. The message of one variant is evidence by itself.
        if returned.variant.is_none()
            && !related
                .relation_reason
                .is_some_and(|reason| reason.establishes_reach(true))
        {
            return None;
        }
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == related.name && test.file == related.file)?;
        let line = expected_at(test, &returned.message)?;
        Some((test, line))
    });
    let Some((test, line)) = expecting else {
        return false;
    };
    let owner = &owner.name;
    finding.recommended_next_step = Some(format!(
        "The related test `{}` ({}:{line}) expects the error message \"{}\", which this line returns, but ripr could not confirm that this line, not another path through `{owner}`, returned it there. Undo only this line's change and run that test: if its assertion fails, the test already covers this line. If it still passes, add an input that reaches this line and assert its error.",
        test.name,
        test.file.display().to_string().replace('\\', "/"),
        returned.message.shown(),
    ));
    true
}

fn owner_of<'a>(probe: &Probe, index: &'a RustIndex) -> Option<&'a FunctionSummary> {
    let id = probe.owner.as_ref()?;
    index.functions().iter().find(|function| function.id == *id)
}

fn returned_message(
    expression: &str,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> Option<Returned> {
    let parsed = parse_clean_source_file_memoized(&format!(
        "fn changed() {{ {}; }}",
        expression.trim().trim_end_matches([';', ','])
    ))?;
    let error = parsed
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::ExprStmt::cast)?
        .expr()?;
    let error = match error {
        ast::Expr::ReturnExpr(exit) => exit.expr()?,
        other => other,
    };
    let error = match error {
        ast::Expr::CallExpr(call) if call.expr()?.syntax().text() == "Err" => only_argument(&call)?,
        ast::Expr::MacroExpr(call) if macro_name(&call.macro_call()?)? == "bail" => {
            ast::Expr::MacroExpr(call)
        }
        _ => return None,
    };
    let (message, variant) = match spelled_message(&error) {
        // A second exit with the same literal would make the advice a guess.
        Some((message, literal)) => {
            if owner.body.matches(literal.as_str()).count() != 1 {
                return None;
            }
            (message, None)
        }
        None => {
            let (message, variant) = variant_message(&error, owner, index)?;
            (message, Some(variant))
        }
    };
    (message.fixed_len() >= SHORTEST_MESSAGE).then_some(Returned { message, variant })
}

/// The message an expression spells itself, with the literal as written.
fn spelled_message(error: &ast::Expr) -> Option<(Message, String)> {
    match error {
        ast::Expr::Literal(literal) => {
            let ast::LiteralKind::String(text) = literal.kind() else {
                return None;
            };
            Some((
                Message::literal(text.value().ok()?.into_owned()),
                text.syntax().text().to_string(),
            ))
        }
        ast::Expr::MethodCallExpr(call)
            if matches!(
                call.name_ref()?.text().to_string().as_str(),
                "into" | "to_string" | "to_owned"
            ) =>
        {
            spelled_message(&call.receiver()?)
        }
        ast::Expr::CallExpr(call)
            if matches!(
                call.expr()?.syntax().text().to_string().as_str(),
                "String::from" | "Box::from" | "anyhow::Error::msg"
            ) =>
        {
            spelled_message(&only_argument(call)?)
        }
        ast::Expr::MacroExpr(call) => {
            let call = call.macro_call()?;
            if !matches!(
                macro_name(&call)?.as_str(),
                "format" | "anyhow" | "bail" | "eyre" | "format_err"
            ) {
                return None;
            }
            let text = leading_string(&call.token_tree()?)?;
            Some((
                Message::template(&text.value().ok()?)?,
                text.syntax().text().to_string(),
            ))
        }
        _ => None,
    }
}

/// The `#[error("..")]` text of the returned variant, when exactly one enum of
/// the workspace has that name and variant and no other variant of it prints a
/// text that holds the same message.
fn variant_message(
    error: &ast::Expr,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> Option<(Message, DeclaredVariant)> {
    let path = match error {
        ast::Expr::PathExpr(value) => value.path(),
        ast::Expr::CallExpr(value) => match value.expr()? {
            ast::Expr::PathExpr(function) => function.path(),
            _ => None,
        },
        ast::Expr::RecordExpr(value) => value.path(),
        _ => None,
    }?;
    let variant = path.segment()?.name_ref()?.text().to_string();
    let type_name = path.qualifier()?.segment()?.syntax().text().to_string();
    let type_name = match (type_name.as_str(), &owner.item.container) {
        (
            "Self",
            FunctionContainer::TraitImpl { self_ty, .. } | FunctionContainer::Inherent { self_ty },
        ) => self_ty.clone(),
        _ => type_name,
    };
    let declaration = format!("enum {type_name}");
    let mut declared = index
        .files()
        .iter()
        .filter(|(_, facts)| facts.source.contains(&declaration))
        .filter_map(|(file, facts)| Some((file, parse_clean_source_file_memoized(&facts.source)?)))
        .flat_map(|(file, parsed)| {
            parsed
                .tree()
                .syntax()
                .descendants()
                .filter_map(ast::Enum::cast)
                .map(|item| (file, item))
                .collect::<Vec<_>>()
        })
        .filter(|(_, item)| item.name().is_some_and(|name| name.text() == type_name));
    let (Some((file, item)), None) = (declared.next(), declared.next()) else {
        return None;
    };
    let mut own = None;
    let mut others = Vec::new();
    for entry in item.variant_list()?.variants() {
        let message = error_attribute(&entry);
        if entry.name().is_some_and(|name| name.text() == variant) {
            own = message.map(|message| (message, entry));
        } else {
            others.extend(message);
        }
    }
    let (own, entry) = own?;
    let printed = |message: &Message| message.0.join("_");
    (!others
        .iter()
        .any(|other| other.is_held_by(&printed(&own)) || own.is_held_by(&printed(other))))
    .then(|| {
        let variant = DeclaredVariant {
            type_name,
            name: variant,
            file: file.clone(),
            item,
            entry,
        };
        (own, variant)
    })
}

fn error_attribute(variant: &ast::Variant) -> Option<Message> {
    Message::template(&error_text(variant)?.value().ok()?)
}

fn error_text(variant: &ast::Variant) -> Option<ast::String> {
    let attribute = variant
        .attrs()
        .find(|attribute| attribute.simple_name().is_some_and(|name| name == "error"))?;
    leading_string(
        &attribute
            .syntax()
            .descendants()
            .find_map(ast::TokenTree::cast)?,
    )
}

/// The line of `test`'s file on which an assertion of `test`, or a local that
/// an assertion compares, holds the message.
fn expected_at(test: &TestFact, message: &Message) -> Option<usize> {
    if is_ignored(test) || test.generated.is_some() {
        return None;
    }
    let body = test.body.to_string();
    // A message with a character that a literal escapes is not looked for.
    if !message.0.iter().all(|part| body.contains(part.as_str())) {
        return None;
    }
    let parsed = SourceFile::parse(&body, ra_ap_syntax::Edition::Edition2024);
    let tree = parsed.tree();
    let held = strings(tree.syntax()).find(|text| {
        text.value().is_ok_and(|value| message.is_held_by(&value))
            && (is_compared(text.syntax()) || is_bound_and_compared(text.syntax(), tree.syntax()))
    })?;
    Some(test.start_line + newlines_before(&body, held.syntax().text_range().start()))
}

fn newlines_before(text: &str, at: TextSize) -> usize {
    text.get(..usize::from(at))
        .map_or(0, |before| before.matches('\n').count())
}

/// Whether an assertion macro compares `token` with something, or a snapshot
/// macro stores it. The failure message of an assertion is neither.
fn is_compared(token: &SyntaxToken) -> bool {
    let Some(call) = token
        .parent_ancestors()
        .filter_map(ast::MacroCall::cast)
        .last()
    else {
        return false;
    };
    let (Some(name), Some(arguments)) = (macro_name(&call), call.token_tree()) else {
        return false;
    };
    let compared = match name.as_str() {
        "assert_snapshot" => return true,
        "assert_eq" | "assert_str_eq" => 2,
        // `assert!(!text.contains(..))` expects the message to be absent.
        "assert"
            if !mask_comments_and_strings(&arguments.syntax().text().to_string()).contains('!') =>
        {
            1
        }
        _ => return false,
    };
    let commas = arguments
        .syntax()
        .children_with_tokens()
        .filter_map(|element| element.into_token())
        .take_while(|other| other.text_range().start() < token.text_range().start())
        .filter(|other| other.text() == ",")
        .count();
    commas < compared
}

/// Whether `token` is the text of a `let` whose name an assertion compares.
fn is_bound_and_compared(token: &SyntaxToken, body: &SyntaxNode) -> bool {
    let mut binding = None;
    for node in token.parent_ancestors() {
        if let Some(statement) = ast::LetStmt::cast(node.clone()) {
            binding = Some(statement);
            break;
        }
        // The text of a call, such as `expect_err("..")`, is not the value.
        if ast::ArgList::can_cast(node.kind())
            || ast::BlockExpr::can_cast(node.kind())
            || ast::ClosureExpr::can_cast(node.kind())
        {
            return false;
        }
    }
    let Some(ast::Pat::IdentPat(name)) = binding.and_then(|statement| statement.pat()) else {
        return false;
    };
    let Some(name) = name.name() else {
        return false;
    };
    body.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| {
            token.kind() == ra_ap_syntax::SyntaxKind::IDENT && token.text() == name.text()
        })
        .any(|token| is_compared(&token))
}

fn strings(node: &SyntaxNode) -> impl Iterator<Item = ast::String> + use<> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter_map(ast::String::cast)
}

/// The first argument of a macro or an attribute, when it is a string.
fn leading_string(arguments: &ast::TokenTree) -> Option<ast::String> {
    arguments
        .syntax()
        .children_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .nth(1)
        .and_then(ast::String::cast)
}

fn macro_name(call: &ast::MacroCall) -> Option<String> {
    Some(call.path()?.segment()?.name_ref()?.text().to_string())
}

fn only_argument(call: &ast::CallExpr) -> Option<ast::Expr> {
    let mut arguments = call.arg_list()?.args();
    match (arguments.next(), arguments.next()) {
        (Some(argument), None) => Some(argument),
        _ => None,
    }
}
