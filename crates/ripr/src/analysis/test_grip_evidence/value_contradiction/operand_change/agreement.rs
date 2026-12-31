//! #20831: whether the tests of a change all agree with both of its versions.
//!
//! An assertion whose operands have one value on both versions observes nothing
//! of a change that another input shows. When no input shows it (`price * qty`
//! as `qty * price`), the test still pins the behavior. So the versions are run
//! on the numbers and texts the code and its tests spell, and the question is
//! asked only when one of these inputs tells them apart.
//!
//! One assertion that tells the versions apart is enough. An exact assertion on
//! the owner that is not read may be that one, so it leaves the credit as it
//! was, and so does a test that may run the owner without naming it.

use super::float::{Float, Width};
use super::{
    BodyOwner, Constants, Operand, OperandFiles, Reading, Receiver, baseline_text,
    compared_operands, count_name_tokens, mask_comments_and_strings,
    parse_clean_source_file_memoized, versions,
};
use crate::analysis::facts::{FunctionSummary, TestFact as TestSummary};
use crate::analysis::test_grip_evidence::run_elsewhere::is_local;
use crate::domain::OracleStrength;
use ra_ap_syntax::{
    AstNode, AstToken, SyntaxKind, SyntaxNode, SyntaxToken, TextSize, ast,
    ast::{HasAttrs, HasName},
};
use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::rc::Rc;

/// How many inputs an owner is tried on.
const MAX_INPUTS: usize = 512;
/// How many numbers and how many texts an input is made from.
const MAX_SEEDS: usize = 48;

/// The tests a question about a change is put to.
pub(in crate::analysis) struct RelatedTests<'a> {
    pub(in crate::analysis) owner: &'a FunctionSummary,
    pub(in crate::analysis) forwarders: &'a [&'a FunctionSummary],
    /// How many of the last `forwarders` only name the owner somewhere: they are
    /// run, but may do more than hand on its result.
    pub(in crate::analysis) carriers: usize,
    pub(in crate::analysis) tests: &'a [&'a TestSummary],
    /// A test and a check it calls, for each check that is written out in
    /// `tests` ([`super::TestCases`]).
    pub(in crate::analysis) checks: &'a [(&'a str, &'a str)],
    /// The owner's file and the files of the tests.
    pub(in crate::analysis) sources: &'a [&'a str],
    pub(in crate::analysis) owner_file: &'a str,
    pub(in crate::analysis) files: OperandFiles<'a>,
}

/// What one assertion on the owner sees of a change.
struct Seen {
    /// Whether it has one value on both versions, a call that is not read
    /// counting as two. `None` when another part of it is not read.
    agrees: Option<bool>,
    /// Whether it is read and has two values.
    apart: bool,
    /// Whether it is an assertion that credits a change.
    strong: bool,
    /// Whether it reads the result through a name that no reader follows to the
    /// call: `let Some(got) = f(5) else { .. }`.
    aside: bool,
}

impl Seen {
    fn unread(strong: bool, aside: bool) -> Self {
        Self {
            agrees: None,
            apart: false,
            strong,
            aside,
        }
    }
}

impl<'a> RelatedTests<'a> {
    /// The owner's body on both versions, when it is read.
    fn versions(&self, baseline: &str) -> Option<(Option<Rc<Receiver>>, Rc<BodyOwner>)> {
        let receiver = Receiver::of(self.owner, self.files);
        let body = versions(
            self.files,
            receiver.as_deref(),
            self.owner.body.as_str(),
            baseline,
        )?;
        Some((receiver, body))
    }

    /// Hand `judge` what each assertion on the owner sees of the change, until
    /// `judge` returns `false`. `both` is `None` when the owner's body is not
    /// read, and then no assertion is.
    fn each_assertion(
        &self,
        baseline: &str,
        both: Option<&(Option<Rc<Receiver>>, Rc<BodyOwner>)>,
        mut judge: impl FnMut(Seen, Option<Reading<'a>>, &'a TestSummary) -> bool,
    ) {
        for test in self.tests {
            // Read with the first assertion that needs them.
            let constants = OnceCell::new();
            let results = OnceCell::new();
            for assertion in &test.assertions {
                let strong = assertion.strength == OracleStrength::Strong;
                let Some(mut reading) = Reading::of(
                    self.owner,
                    self.forwarders,
                    test,
                    &assertion.text,
                    self.files,
                ) else {
                    continue;
                };
                let operands = compared_operands(&assertion.text, reading.test_body);
                let holds_call = reading.call_tokens(&mask_comments_and_strings(&assertion.text))
                    > 0
                    || operands.iter().any(|operand| {
                        reading
                            .may_hold_call(operand.binding.as_deref().unwrap_or(&operand.text), 0)
                    })
                    // `format!("{end:?}")` reads a local that no operand spells.
                    || captured_names(&assertion.text).any(|name| reading.may_hold_call(name, 0));
                let Some((receiver, body)) = both else {
                    if (holds_call || reading.call_tokens(&test.body) > 0)
                        && !judge(Seen::unread(strong, false), Some(reading), test)
                    {
                        return;
                    }
                    continue;
                };
                let read_with_the_body = |reading: &mut Reading<'a>| {
                    reading.body_owner = Some(Rc::clone(body));
                    reading.receiver = receiver.clone();
                    reading.constants = Rc::clone(constants.get_or_init(|| {
                        Rc::new(Constants::read(self.owner, baseline, test, self.files))
                    }));
                };
                // #20986: an assertion after the call reads what the owner wrote.
                if !holds_call && (!body.writes_any() || reading.call_tokens(&test.body) == 0) {
                    let aside = results
                        .get_or_init(|| names_of_results(&test.body, &reading.names))
                        .iter()
                        .any(|name| count_name_tokens(&assertion.text, name) > 0);
                    if aside {
                        read_with_the_body(&mut reading);
                        if !judge(Seen::unread(strong, true), Some(reading), test) {
                            return;
                        }
                    }
                    continue;
                }
                read_with_the_body(&mut reading);
                let seen = if holds_call {
                    Seen {
                        agrees: reading.agree(&operands).filter(|_| !operands.is_empty()),
                        apart: reading.tells_apart(&operands),
                        strong,
                        aside: false,
                    }
                } else {
                    let agrees = reading.leaves_one_value(&operands);
                    Seen {
                        agrees,
                        apart: agrees == Some(false),
                        strong,
                        aside: false,
                    }
                };
                if !judge(seen, Some(reading), test) {
                    return;
                }
            }
        }
    }

    /// Whether every call whose result a test drops has a value on both
    /// versions: one that panics fails the test, though no assertion reads it.
    fn dropped_calls_return(
        &self,
        baseline: &str,
        (receiver, body): &(Option<Rc<Receiver>>, Rc<BodyOwner>),
    ) -> bool {
        body.writes_any()
            || self
                .tests
                .iter()
                .filter(|test| test.body.contains("let "))
                .all(|test| {
                    let last = test.assertions.last().map_or("", |last| &last.text);
                    Reading::of(self.owner, self.forwarders, test, last, self.files).is_none_or(
                        |mut reading| {
                            reading.body_owner = Some(Rc::clone(body));
                            reading.receiver = receiver.clone();
                            reading.constants =
                                Rc::new(Constants::read(self.owner, baseline, test, self.files));
                            reading.dropped_calls_return()
                        },
                    )
                })
    }
}

/// #21263: whether an assertion of a test that calls the owner has another
/// value with `baseline` as the owner's text. A strong one that is not read may
/// have, unless each call in its test gives one value with both texts. A test
/// that runs the owner only through a function that is not read shows nothing
/// of a limit, whatever it compares.
pub(in crate::analysis) fn a_test_may_tell_apart(
    baseline: &str,
    related: &RelatedTests<'_>,
) -> bool {
    let both = related.versions(baseline);
    let direct = related.forwarders.len() - related.carriers;
    let calls_the_owner = |test: &TestSummary| {
        std::iter::once(related.owner)
            .chain(related.forwarders.iter().copied().take(direct))
            .any(|function| count_name_tokens(&test.body, &function.name) > 0)
    };
    let mut apart = false;
    related.each_assertion(baseline, both.as_ref(), |seen, reading, test| {
        apart = seen.apart
            || (seen.strong
                && seen.agrees != Some(true)
                && match reading.and_then(|reading| reading.its_calls()) {
                    Some(agree) => !agree,
                    None => calls_the_owner(test),
                });
        !apart
    });
    apart
}

/// Whether some assertion of the tests calls the owner or a forwarder, none of
/// them tells the versions apart or may do so, and another input does. When a
/// `call_is_gone` in the old text, no such input is asked for: the question is
/// whether a test notices the call gone, and none that agrees does.
pub(in crate::analysis) fn tests_agree_on_the_change(
    change: Option<(&str, &str)>,
    call_is_gone: bool,
    related: &RelatedTests<'_>,
) -> bool {
    let RelatedTests {
        owner,
        forwarders,
        tests,
        files,
        ..
    } = *related;
    let current = owner.body.as_str();
    let Some(baseline) = baseline_text(current, change, files.old_owner) else {
        return false;
    };
    let Some(both) = related.versions(&baseline) else {
        return false;
    };
    let body = &both.1;
    let mut agreeing = None;
    // Two functions may share the owner's name (`delay_ms(clamp::delay_ms(1))`).
    if tests
        .iter()
        .any(|test| calls_two_paths(&test.body, &owner.name))
        || !related.dropped_calls_return(&baseline, &both)
        || related.a_test_renews_a_type()
    {
        return false;
    }
    let mut all_agree = true;
    related.each_assertion(&baseline, Some(&both), |seen, reading, _| {
        // What is made of a result that is the same on both versions is too.
        let calls = match seen.agrees {
            None => reading.as_ref().and_then(Reading::its_calls),
            Some(_) => None,
        };
        // Another assertion still has to be read and to agree, unless this one
        // is made of a result that differs: `assert_eq!(vec![got], ..)`.
        if seen.aside && calls.is_none() {
            return true;
        }
        all_agree = seen.agrees == Some(true) || calls == Some(true);
        if all_agree {
            agreeing = reading;
        }
        all_agree
    });
    if !all_agree {
        return false;
    }
    let names: Vec<&str> = std::iter::once(owner)
        .chain(forwarders.iter().copied())
        .map(|function| function.name.as_str())
        .collect();
    if agreeing.is_none()
        || tests
            .iter()
            .any(|test| checks_by_hand(&test.body, &names, body.writes_any()))
        || run_by_another_name(related)
    {
        return false;
    }
    agreeing.is_some_and(|reading| {
        if call_is_gone {
            return true;
        }
        let texts = tests.iter().map(|test| test.body.as_str());
        let seeds = Seeds::read([current, baseline.as_str()].into_iter().chain(texts));
        body.separates(&reading, &seeds)
    })
}

impl RelatedTests<'_> {
    /// Whether a test's file declares a type under the name of one that the
    /// owner's file declares, so that `Fake(2)` in the test is not the `Fake`
    /// whose methods are run (#22839).
    fn a_test_renews_a_type(&self) -> bool {
        let types = self.files.types();
        self.sources
            .iter()
            .filter(|source| **source != self.owner_file)
            .any(|source| {
                parse_clean_source_file_memoized(source).is_none_or(|parse| {
                    parse
                        .tree()
                        .syntax()
                        .descendants()
                        .filter_map(ast::Adt::cast)
                        .any(|item| types.declares_otherwise(&item))
                })
            })
    }
}

/// The names of `body` that may hold a result of one of the functions in
/// `names`: what a `let`, an `if let`, a `match` arm, a loop or a closure binds
/// beside a call, or beside another such name.
fn names_of_results(body: &str, names: &[&str]) -> Vec<String> {
    let Some(parse) = parse_clean_source_file_memoized(body) else {
        return Vec::new();
    };
    let tree = parse.tree();
    let bound: Vec<(String, String)> = tree
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter_map(|pattern| {
            let from = pattern.syntax().ancestors().find_map(|node| {
                let from = match &node {
                    node if ast::LetStmt::can_cast(node.kind()) => {
                        ast::LetStmt::cast(node.clone())?
                            .initializer()?
                            .syntax()
                            .clone()
                    }
                    node if ast::LetExpr::can_cast(node.kind()) => {
                        ast::LetExpr::cast(node.clone())?.expr()?.syntax().clone()
                    }
                    node if ast::ForExpr::can_cast(node.kind()) => {
                        ast::ForExpr::cast(node.clone())?
                            .iterable()?
                            .syntax()
                            .clone()
                    }
                    node if ast::MatchArm::can_cast(node.kind()) => {
                        let choice = node.ancestors().find_map(ast::MatchExpr::cast)?;
                        choice.expr()?.syntax().clone()
                    }
                    node if ast::ClosureExpr::can_cast(node.kind()) => node
                        .ancestors()
                        .find_map(ast::MethodCallExpr::cast)?
                        .syntax()
                        .clone(),
                    _ => return None,
                };
                Some(from.text().to_string())
            })?;
            Some((pattern.name()?.text().to_string(), from))
        })
        .collect();
    let mut held: Vec<String> = Vec::new();
    loop {
        let more: Vec<String> = bound
            .iter()
            .filter(|(name, from)| {
                !held.contains(name)
                    && names
                        .iter()
                        .copied()
                        .chain(held.iter().map(String::as_str))
                        .any(|name| count_name_tokens(from, name) > 0)
            })
            .map(|(name, _)| name.clone())
            .collect();
        if more.is_empty() {
            return held;
        }
        held.extend(more);
    }
}

impl Reading<'_> {
    /// Whether each call of the functions in the test has one value on both
    /// versions, so that nothing made of it differs, or some call has two.
    /// `None` when the test makes no such call or one is not read. A name
    /// outside a parsed call may be another call.
    fn its_calls(&self) -> Option<bool> {
        self.body_owner.as_ref().filter(|body| !body.writes_any())?;
        let calls: Vec<ast::Expr> = parse_clean_source_file_memoized(self.test_body)
            .into_iter()
            .flat_map(|parse| parse.tree().syntax().descendants())
            .filter_map(ast::CallExpr::cast)
            .filter(|call| self.callee(call).is_some())
            .map(ast::Expr::CallExpr)
            .collect();
        let mut unread = calls.is_empty() || calls.len() != self.call_tokens(self.test_body);
        for call in &calls {
            match self.on_both(call) {
                Some((changed, unchanged)) if changed.is_read() && unchanged.is_read() => {
                    if !changed.same(&unchanged) {
                        return Some(false);
                    }
                }
                _ => unread = true,
            }
        }
        (!unread).then_some(true)
    }

    /// Whether every call whose result the test drops (`let _ = owner(5);`) has
    /// a value on both versions.
    fn dropped_calls_return(&self) -> bool {
        parse_clean_source_file_memoized(self.test_body).is_some_and(|parse| {
            parse
                .tree()
                .syntax()
                .descendants()
                .filter_map(ast::LetStmt::cast)
                .filter(|binding| match binding.pat() {
                    Some(ast::Pat::IdentPat(pattern)) => pattern.name().is_none_or(|name| {
                        count_name_tokens(&mask_comments_and_strings(self.test_body), name.text())
                            < 2
                    }),
                    _ => true,
                })
                .filter_map(|binding| binding.initializer())
                .filter(|initializer| holds_one_call(initializer, &self.names))
                .all(|initializer| {
                    self.on_both(&initializer).is_some_and(|versions| {
                        !matches!(versions, (Operand::Unread(_), _) | (_, Operand::Unread(_)))
                    })
                })
        })
    }
}

/// Whether the test in `body` does more with a result of one of the functions
/// in `names` than compare it in an assertion: `if owner(5) != 7 { panic!() }`,
/// `let Some(n) = owner(5) else { .. }`, `owner(5).unwrap();`. A local that
/// holds such a result is followed the same way. A call alone (`owner(5);`) may
/// be there to panic, unless the function `writes` what an assertion then reads.
fn checks_by_hand(body: &str, names: &[&str], writes: bool) -> bool {
    let Some(parse) = parse_clean_source_file_memoized(body) else {
        return true;
    };
    let file = parse.tree();
    let tokens = |node: &SyntaxNode| {
        node.descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| matches!(token.kind(), SyntaxKind::IDENT | SyntaxKind::STRING))
            .collect::<Vec<_>>()
    };
    let mut held: Vec<String> = names.iter().map(|name| (*name).to_string()).collect();
    // The locals an assertion has to name, since what fills them may panic.
    let mut unasserted = Vec::new();
    for binding in file.syntax().descendants().filter_map(ast::LetStmt::cast) {
        let Some(initializer) = binding.initializer() else {
            continue;
        };
        if !tokens(initializer.syntax())
            .iter()
            .any(|token| held.iter().any(|name| spells(token, name)))
        {
            continue;
        }
        let bare = matches!(
            initializer,
            ast::Expr::CallExpr(_) | ast::Expr::MethodCallExpr(_)
        ) && holds_one_call(&initializer, names);
        match (binding.pat(), binding.let_else()) {
            (Some(ast::Pat::IdentPat(name)), None) if name.pat().is_none() => {
                let Some(name) = name.name() else {
                    return true;
                };
                if !bare {
                    unasserted.push(name.text().to_string());
                }
                held.push(name.text().to_string());
            }
            (Some(ast::Pat::WildcardPat(_)), None) if bare => {}
            _ => return true,
        }
    }
    for token in tokens(file.syntax()) {
        if !held.iter().any(|name| spells(&token, name)) {
            continue;
        }
        let place = token.parent_ancestors().find_map(|node| {
            if ast::Fn::can_cast(node.kind())
                || ast::UseTree::can_cast(node.kind())
                || ast::LetStmt::can_cast(node.kind())
            {
                return Some(Place::Harmless);
            }
            if let Some(call) = ast::MacroCall::cast(node.clone()) {
                let name = call.path()?.segment()?.name_ref()?;
                return match name.text() {
                    // They build a value, and what takes it decides.
                    "vec" | "format" => None,
                    name if name.contains("assert") => Some(Place::Asserted),
                    _ => Some(Place::Checked),
                };
            }
            // A block's last expression has no `;`.
            if ast::Expr::can_cast(node.kind())
                && node
                    .parent()
                    .is_some_and(|parent| ast::StmtList::can_cast(parent.kind()))
            {
                return Some(Place::Checked);
            }
            let statement = ast::ExprStmt::cast(node)?;
            Some(match statement.expr() {
                Some(call) if writes && holds_one_call(&call, names) => Place::Harmless,
                _ => Place::Checked,
            })
        });
        match place {
            Some(Place::Harmless) => {}
            Some(Place::Asserted) => unasserted.retain(|name| name != token.text()),
            Some(Place::Checked) | None => return true,
        }
    }
    !unasserted.is_empty()
}

/// Whether `token` is `name`, or a text that captures it (`"{name:?}"`).
fn spells(token: &SyntaxToken, name: &str) -> bool {
    if token.kind() == SyntaxKind::IDENT {
        return token.text() == name;
    }
    captured_names(token.text()).any(|captured| captured == name)
}

/// The names that the format texts of `text` capture.
fn captured_names(text: &str) -> impl Iterator<Item = &str> {
    text.split('{').skip(1).filter_map(|after| {
        let end = after.find([':', '}', '$'])?;
        Some(&after[..end]).filter(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|letter| letter.is_alphanumeric() || letter == '_')
        })
    })
}

/// The method through which the standard library calls the trait function
/// `name`: `Seed(5).into()` runs a `from`.
fn runs_through(name: &str) -> Option<&'static str> {
    match name {
        "from" => Some("into"),
        "try_from" => Some("try_into"),
        "from_str" => Some("parse"),
        "from_iter" => Some("collect"),
        _ => None,
    }
}

/// Whether `token` is a method called on a string literal.
fn follows_a_text(token: &SyntaxToken) -> bool {
    std::iter::successors(token.prev_token(), SyntaxToken::prev_token)
        .find(|before| !before.kind().is_trivia() && before.kind() != SyntaxKind::DOT)
        .is_some_and(|before| before.kind() == SyntaxKind::STRING)
}

/// Whether `body` calls `name` under more than one path (`f(..)`, `m::f(..)`).
/// A macro's tokens are read too.
fn calls_two_paths(body: &str, name: &str) -> bool {
    let Some(parse) = parse_clean_source_file_memoized(body) else {
        return true;
    };
    let mut only: Option<String> = None;
    for call in parse
        .tree()
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT && token.text() == name)
        .filter(is_called)
    {
        // The nearest token first, which two paths still differ by.
        let path: String = std::iter::successors(call.prev_token(), SyntaxToken::prev_token)
            .filter(|before| !before.kind().is_trivia())
            .take_while(|before| {
                matches!(
                    before.kind(),
                    SyntaxKind::IDENT
                        | SyntaxKind::COLON
                        | SyntaxKind::COLON2
                        | SyntaxKind::SUPER_KW
                        | SyntaxKind::CRATE_KW
                        | SyntaxKind::SELF_KW
                )
            })
            .map(|before| before.text().to_string())
            .collect();
        match &only {
            Some(known) if *known != path => return true,
            Some(_) => {}
            None => only = Some(path),
        }
    }
    false
}

/// What a test does with a name.
enum Place {
    Harmless,
    Asserted,
    Checked,
}

/// Whether `expr` is a call of one of `names` and nothing around it.
fn holds_one_call(expr: &ast::Expr, names: &[&str]) -> bool {
    let name = match expr {
        ast::Expr::CallExpr(call) => match call.expr() {
            Some(ast::Expr::PathExpr(callee)) => callee
                .path()
                .and_then(|path| path.segment()?.name_ref())
                .map(|name| name.text().to_string()),
            _ => None,
        },
        ast::Expr::MethodCallExpr(call) => call.name_ref().map(|name| name.text().to_string()),
        _ => None,
    };
    name.is_some_and(|name| names.contains(&name.as_str()))
}

/// Whether one of `tests` may run the owner through something else than a call
/// that names it or a forwarder: a function of these files that calls it
/// (`fn check(n: u64) { assert_eq!(owner(n), 7); }`), a value that holds it
/// (`const F: fn(u64) -> u64 = owner;`) or an import that renames it. A file
/// that does not parse cannot show that none does.
fn run_by_another_name(related: &RelatedTests<'_>) -> bool {
    let RelatedTests {
        owner,
        forwarders,
        tests,
        checks,
        sources,
        ..
    } = *related;
    let mut mentions: Vec<Mention> = Vec::new();
    let stand_in = runs_through(&owner.name);
    for (file, source) in sources.iter().enumerate() {
        let Some(parse) = parse_clean_source_file_memoized(source) else {
            return true;
        };
        for token in parse
            .tree()
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.kind() == SyntaxKind::IDENT)
        {
            let named = token.text() == owner.name;
            // #21819: `f` in `fn fmt(&self, f: &mut Formatter)` is no function.
            if named && is_local(&token) {
                continue;
            }
            let around = token
                .parent_ancestors()
                .skip_while(|node| {
                    ast::Name::can_cast(node.kind()) || ast::NameRef::can_cast(node.kind())
                })
                .find_map(|node| {
                    (ast::Fn::can_cast(node.kind()) || ast::UseTree::can_cast(node.kind()))
                        .then_some(node)
                });
            let declares = token
                .parent()
                .is_some_and(|parent| ast::Name::can_cast(parent.kind()));
            match around {
                _ if declares => {}
                Some(node) if ast::UseTree::can_cast(node.kind()) => {
                    if named && ast::UseTree::cast(node).is_some_and(|leaf| leaf.rename().is_some())
                    {
                        return true;
                    }
                }
                Some(node) => {
                    if named && !is_called(&token) {
                        return true;
                    }
                    let Some(function) = ast::Fn::cast(node) else {
                        continue;
                    };
                    let is_test = function
                        .attrs()
                        .any(|attribute| attribute.syntax().text().to_string().contains("test"));
                    // No test names a `from` that `.into()` runs. A text is
                    // made into a `String` by the library's own.
                    if is_test
                        && stand_in.is_some_and(|name| token.text() == name)
                        && !(token.text() == "into" && follows_a_text(&token))
                    {
                        return true;
                    }
                    let is_implicit = function
                        .syntax()
                        .ancestors()
                        .find_map(ast::Impl::cast)
                        .is_some_and(|block| block.trait_().is_some());
                    if let Some(from) = function.name() {
                        mentions.push(Mention {
                            from: from.text().to_string(),
                            at: (file, function.syntax().text_range().start()),
                            is_test,
                            is_implicit,
                            name: token.text().to_string(),
                        });
                    }
                }
                None if named => return true,
                None => {}
            }
        }
    }
    // The functions that run the owner, directly or through one another.
    let mut runs: Vec<&str> = vec![owner.name.as_str()];
    while let Some(next) = mentions.iter().find(|mention| {
        !mention.is_test
            && runs.contains(&mention.name.as_str())
            && !runs.contains(&mention.from.as_str())
    }) {
        runs.push(&next.from);
    }
    if mentions.iter().any(|mention| {
        mention.is_implicit && mention.from != owner.name && runs.contains(&mention.name.as_str())
    }) {
        return true;
    }
    // Tests of one name in two modules are told apart by their number.
    let is_written_out = |call: &Mention| {
        let written_out = checks
            .iter()
            .filter(|(test, check)| *test == call.from && *check == call.name)
            .count();
        let calling: BTreeSet<_> = mentions
            .iter()
            .filter(|mention| {
                mention.is_test && mention.from == call.from && mention.name == call.name
            })
            .map(|mention| mention.at)
            .collect();
        calling.len() <= written_out
    };
    mentions
        .iter()
        .filter(|mention| mention.is_test && runs.contains(&mention.name.as_str()))
        .any(|mention| {
            if mention.name == owner.name {
                !tests.iter().any(|test| test.name == mention.from)
            } else {
                !forwarders
                    .iter()
                    .any(|forwarder| forwarder.name == mention.name)
                    && !is_written_out(mention)
            }
        })
}

/// One name a function's text spells.
struct Mention {
    from: String,
    /// Where that function stands: its file's position and its offset there.
    at: (usize, TextSize),
    is_test: bool,
    /// Whether it is a trait's method, which an operator or a macro may call.
    is_implicit: bool,
    name: String,
}

/// Whether `token` is what a call calls. A macro's tokens are read too.
fn is_called(token: &SyntaxToken) -> bool {
    std::iter::successors(token.next_token(), SyntaxToken::next_token)
        .find(|next| !next.kind().is_trivia())
        .is_some_and(|next| next.kind() == SyntaxKind::L_PAREN)
}

/// The numbers and texts to try an owner on.
pub(super) struct Seeds {
    pub(super) numbers: Vec<i128>,
    pub(super) texts: Vec<String>,
    decimals: Vec<f64>,
}

impl Seeds {
    fn read<'a>(sources: impl Iterator<Item = &'a str>) -> Self {
        let mut seeds = Self {
            numbers: vec![0, 1, 2, 3, 7, -1],
            texts: ["", "a", "ab", " a "].map(str::to_string).to_vec(),
            decimals: Vec::new(),
        };
        for source in sources {
            if seeds.numbers.len() >= MAX_SEEDS && seeds.texts.len() >= MAX_SEEDS {
                break;
            }
            let Some(parse) = parse_clean_source_file_memoized(source) else {
                continue;
            };
            // Numbers for a text that is parsed.
            let is_parsed = source.contains("parse") || source.contains("from_str_radix");
            if is_parsed {
                for number in ["1", "12", "10", "-3", "300"] {
                    keep(&mut seeds.texts, number.to_string());
                }
            }
            for token in parse
                .tree()
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
            {
                if let Some(number) = ast::IntNumber::cast(token.clone()) {
                    if let Ok(value) = number.value()
                        && let Ok(value) = i128::try_from(value)
                    {
                        for value in [value, value + 1, value - 1, -value] {
                            keep(&mut seeds.numbers, value);
                        }
                    }
                } else if let Some(number) = ast::FloatNumber::cast(token.clone()) {
                    if let Ok(value) = number.value_string().parse::<f64>() {
                        keep(&mut seeds.decimals, value);
                        // #23364: `n as f64 >= 10.0` turns at a whole number.
                        if value.fract() == 0.0
                            && let Ok(whole) = value.to_string().parse::<i128>()
                        {
                            for whole in [whole, whole + 1, whole - 1] {
                                keep(&mut seeds.numbers, whole);
                            }
                        }
                    }
                } else if let Some(letter) = ast::Char::cast(token.clone()) {
                    if let Ok(letter) = letter.value() {
                        keep_cut(&mut seeds.texts, &letter.to_string(), is_parsed);
                    }
                } else if let Some(text) = ast::String::cast(token)
                    && let Ok(text) = text.value()
                {
                    keep_cut(&mut seeds.texts, &text, is_parsed);
                    keep(&mut seeds.texts, text.into_owned());
                }
            }
        }
        // A changed `to_lowercase()` shows in the other letter case only.
        for text in seeds.texts.clone() {
            keep(&mut seeds.texts, text.to_ascii_uppercase());
            keep(&mut seeds.texts, text.to_ascii_lowercase());
        }
        seeds
    }

    /// The letters of the texts, then one of each usual kind.
    pub(super) fn letters(&self) -> impl Iterator<Item = char> {
        let mut letters: Vec<char> = Vec::new();
        for letter in self
            .texts
            .iter()
            .flat_map(|text| text.chars())
            .chain("aZ1 _é".chars())
        {
            if !letters.contains(&letter) && letters.len() < MAX_SEEDS {
                letters.push(letter);
            }
        }
        letters.into_iter()
    }

    /// The decimals, and the whole numbers with a half after each.
    pub(super) fn floats(&self, ty: Width) -> Vec<Operand> {
        let whole = self.numbers.iter().filter_map(|value| {
            let value = i32::try_from(*value).ok()?;
            // The last one is no round number after a `* 100.0` either.
            Some([0.0, 0.5, 0.375_678_9].map(|part| f64::from(value) + part))
        });
        self.decimals
            .iter()
            .copied()
            .chain(whole.flatten())
            .filter_map(|value| Float::literal(value, None)?.held(ty))
            .map(Operand::Float)
            .collect()
    }
}

/// A text that `mark` cuts in three, and one with it at both ends, when it is
/// one or two signs. Where the parts are parsed, numbers stand between the marks.
fn keep_cut(kept: &mut Vec<String>, mark: &str, is_parsed: bool) {
    if (1..=2).contains(&mark.len()) && mark.chars().all(|sign| sign.is_ascii_punctuation()) {
        if is_parsed {
            keep(kept, format!("3{mark}4"));
            keep(kept, format!("5{mark}3{mark}4"));
        }
        keep(kept, format!("a{mark}b{mark}c"));
        keep(kept, format!("{mark}a{mark}"));
    }
}

fn keep<T: PartialEq>(kept: &mut Vec<T>, value: T) {
    if kept.len() < MAX_SEEDS && !kept.contains(&value) {
        kept.push(value);
    }
}

/// Up to [`MAX_INPUTS`] ways to take one value from each of `choices`: every
/// one when they are that few, and a fixed spread of them otherwise.
pub(super) fn combinations(choices: &[Vec<Operand>]) -> impl Iterator<Item = Vec<Operand>> {
    let all = choices
        .iter()
        .try_fold(1usize, |all, of| all.checked_mul(of.len()))
        .filter(|all| *all <= MAX_INPUTS);
    (0..all.unwrap_or(MAX_INPUTS)).filter_map(move |round| {
        let mut rest = round;
        choices
            .iter()
            .enumerate()
            .map(|(position, of)| {
                let at = if all.is_some() {
                    let at = rest % of.len();
                    rest /= of.len();
                    at
                } else {
                    // The high bits of a product depend on every bit of the
                    // round, so the positions do not move together.
                    let turn = u64::try_from(round + position * MAX_INPUTS + 1).ok()?;
                    let mixed = turn.wrapping_mul(0x9E37_79B9_7F4A_7C15);
                    let mixed = (mixed ^ (mixed >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                    usize::try_from(mixed >> 40).ok()? % of.len()
                };
                of.get(at).cloned()
            })
            .collect()
    })
}
