//! Expectations computed from the code under test pin nothing (RIPR-SPEC-0238
//! rule 1, extended).
//!
//! `assertEqual(f(2), f(2))` is already read as a tautology because both
//! operands are the same tokens. The same emptiness hides behind a binding or
//! a rewrite: `self.expected = f(2)` in `setUp`, a class attribute or module
//! constant `EXP = f(2)`, a local `e = f(2)`, `g(2)` where `g` forwards to
//! `f`, `f(2) + 0`, `f(1) * 2`, or `f(2) - f(2) == 0`. The expected side runs
//! the changed code too, so the assertion passes before and after the change.
//!
//! This pass runs once workspace owners and tests are both known. For each
//! exact-value comparison of two operands it expands both sides through the
//! bindings visible to the test (test-local assignments, `setUp`-style hooks
//! and class attributes of the test's class and its same-file bases, module
//! constants, same-file and conftest fixtures), and reads every call of a
//! workspace owner on either side, closed over the owners' own bodies
//! (forwarders). When the owner calls of one side reach the other side's, the
//! comparison relates the code under test to itself and is read as a weak
//! relational check.
//!
//! The scan is over source text, not a node allow-list, so no expression form
//! can hide an owner call from it: an unknown form that mentions an owner
//! demotes, and a form that mentions none (a literal, an independent name, a
//! call of a function unrelated to the other side) keeps its credit. A name
//! with several candidate bindings is expanded through all of them.

use super::approx_band::parse_expression;
use super::source_utils::text_for_range;
use super::{PythonAssertion, PythonImport, PythonOracleShape, PythonOwner, PythonTest};
use crate::domain::{OracleKind, OracleStrength};
use rayon::prelude::*;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use super::source_facts::parse_module_result;

/// Hooks whose `self.attr = ...` writes a test of the class may read.
const SETUP_HOOKS: [&str; 4] = ["setUp", "setUpClass", "setup_method", "setup_class"];
/// Expansion depth through chained bindings (`a = b`, `b = f(2)`).
const MAX_EXPANSION_DEPTH: usize = 4;
/// Depth of the owner-body forwarder closure.
const MAX_FORWARD_DEPTH: usize = 4;

/// Demote every exact-value comparison whose two sides reach the same
/// workspace owner.
///
/// Each test is decided from its own assertions, its file's bindings and the
/// read-only owner index, so files are bound and tests decided in parallel;
/// the result does not depend on the order.
pub(super) fn demote_derived_expectations<'a, 'b, 'o>(
    tests: &mut [PythonTest],
    owners: impl IntoIterator<Item = &'o PythonOwner>,
    read_source: impl Fn(&Path) -> Option<&'a str> + Sync,
    stored_bindings: impl Fn(&Path) -> Option<&'b FileBindings> + Sync,
) {
    let index = OwnerIndex::new(owners, &read_source);
    if index.is_empty() {
        return;
    }
    // Bindings only widen what an operand reads, and a pair relates only when
    // both operands reach an owner call. An operand that names nothing (a
    // literal) reaches none, so a test whose every pair has one is decided
    // without parsing its file again.
    let wanted: BTreeSet<PathBuf> = tests
        .iter()
        .filter(|test| test.assertions.iter().any(is_exact_comparison) && needs_bindings(test))
        .map(|test| test.file.clone())
        .collect();
    // The source-fact pass records each test file's bindings from its own
    // parse; a file without them (not a workspace test file, or a parse that
    // failed) is parsed here, so the answer is the same either way.
    let files: BTreeMap<PathBuf, Option<(&'a str, Bindable<'b>)>> = wanted
        .into_par_iter()
        .map(|file| {
            let bindings = read_source(&file).and_then(|source| {
                if let Some(stored) = stored_bindings(&file) {
                    return Some((source, Bindable::Stored(stored)));
                }
                match parse_module_result(&file, source) {
                    Ok(Mod::Module(module)) => {
                        Some((source, Bindable::Read(FileBindings::read(&module.body))))
                    }
                    _ => None,
                }
            });
            (file, bindings)
        })
        .collect();
    tests.par_iter_mut().for_each(|test| {
        if !test.assertions.iter().any(is_exact_comparison) {
            return;
        }
        let bindings = files
            .get(&test.file)
            .and_then(Option::as_ref)
            .map(|(source, bindings)| (*source, bindings.get()));
        let scope = TestScope::new(test, bindings);
        let imports: BTreeMap<String, String> = test
            .imports
            .iter()
            .map(|import| (import.alias.clone(), import.imported.clone()))
            .collect();
        let flags: Vec<bool> = test
            .assertions
            .iter()
            .map(|assertion| {
                is_exact_comparison(assertion) && derived(assertion, &scope, &imports, &index)
            })
            .collect();
        for (assertion, flag) in test.assertions.iter_mut().zip(flags) {
            if flag {
                assertion.oracle_kind = OracleKind::RelationalCheck;
                assertion.oracle_strength = OracleStrength::Weak;
                if assertion.oracle_shape == PythonOracleShape::ExactAssertion {
                    assertion.oracle_shape = PythonOracleShape::BoundaryAssertion;
                }
            }
        }
    });
}

/// Whether some exact comparison of the test has a pair whose two operands
/// both read a name, the only pairs bindings can relate.
pub(super) fn needs_bindings(test: &PythonTest) -> bool {
    test.assertions
        .iter()
        .filter(|assertion| is_exact_comparison(assertion))
        .any(|assertion| {
            comparison_pairs(assertion)
                .any(|(left, right)| reads_a_name(left) && reads_a_name(right))
        })
}

/// A repo run can stream production files when there is no workspace-dependent
/// expectation. Besides a pair of names, a value may cancel itself against a literal.
pub(super) fn needs_owner_check(test: &PythonTest) -> bool {
    needs_bindings(test)
        || test
            .assertions
            .iter()
            .filter(|a| is_exact_comparison(a))
            .any(|a| {
                comparison_pairs(a)
                    .any(|(left, right)| cancels_itself(left) || cancels_itself(right))
            })
}

/// Whether the operand text holds an identifier outside strings and comments.
pub(super) fn reads_a_name(operand: &str) -> bool {
    tokens(operand)
        .iter()
        .any(|token| matches!(token, Token::Chain { .. } | Token::Ident { .. }))
}

fn is_exact_comparison(assertion: &PythonAssertion) -> bool {
    assertion.oracle_kind == OracleKind::ExactValue
        && assertion.oracle_strength == OracleStrength::Strong
        && (assertion
            .known_equality_helper
            .as_ref()
            .is_some_and(|helper| helper.established == Some(true))
            || (assertion.observed_operands.len() >= 2
                && assertion.observed_operands.len().is_multiple_of(2)))
}

/// A library helper stores the operands of its equality separately from
/// unittest and plain assert operand ranges.
fn comparison_pairs(assertion: &PythonAssertion) -> impl Iterator<Item = (&str, &str)> {
    let helper = assertion.known_equality_helper.as_ref().filter(|helper| {
        assertion.observed_operands.is_empty() && helper.established == Some(true)
    });
    assertion
        .observed_operands
        .chunks_exact(2)
        .map(|pair| (pair[0].0.as_str(), pair[1].0.as_str()))
        .chain(helper.map(|helper| (helper.left.as_str(), helper.right.as_str())))
}

/// Whether every compared pair of the assertion relates the owner to itself.
fn derived(
    assertion: &PythonAssertion,
    scope: &TestScope<'_>,
    imports: &BTreeMap<String, String>,
    index: &OwnerIndex<'_, '_>,
) -> bool {
    comparison_pairs(assertion).all(|(left, right)| {
        cancels_itself(left) || cancels_itself(right) || scope.relates(left, right, imports, index)
    })
}

/// `f(2) - f(2)`, `f(2) / f(2)`, `f(2) // f(2)`, `f(2) % f(2)`, `f(2) ^ f(2)`:
/// a call minus (or over, or xor) itself is a constant whatever `f` returns.
fn cancels_itself(operand: &str) -> bool {
    // Cheap precheck before parsing: the shape needs a call on a side of one
    // of the cancelling operators (`//` is covered by `/`). Parsing every
    // operand of every exact comparison was a measurable share of a warm check.
    if !operand.contains('(') || !operand.contains(['-', '/', '%', '^']) {
        return false;
    }
    let Some(Expr::BinOp(binop)) = parse_expression(operand) else {
        return false;
    };
    if !matches!(
        binop.op,
        ast::Operator::Sub
            | ast::Operator::Div
            | ast::Operator::FloorDiv
            | ast::Operator::Mod
            | ast::Operator::BitXor
    ) {
        return false;
    }
    let source = wrapped(operand);
    let left = compact(&text_for_range(&source, binop.left.range()));
    let right = compact(&text_for_range(&source, binop.right.range()));
    left.contains('(') && left == right
}

/// `parse_expression` parses `_ = (\n{text}\n)\n`; its ranges index that source.
fn wrapped(text: &str) -> String {
    format!("_ = (\n{text}\n)\n")
}

fn compact(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

/// The workspace owners by name, with the owner names each one's body calls
/// read on first use. Lexing every owner body of the workspace up front cost
/// more than the rest of a warm Python check on a large repository; a
/// comparison only ever reaches the owners its operands name.
struct OwnerIndex<'o, 'a> {
    sites: BTreeMap<&'o str, Vec<&'o PythonOwner>>,
    read_source: &'o (dyn Fn(&Path) -> Option<&'a str> + Sync),
    lines_by_file: Mutex<BTreeMap<&'o Path, Arc<Vec<&'a str>>>>,
    /// Owner name to the owner names its bodies call (memoized).
    callees: Mutex<BTreeMap<String, Arc<BTreeSet<String>>>>,
    /// Owner name to every owner its bodies reach within
    /// `MAX_FORWARD_DEPTH` calls, itself included (memoized). Every
    /// comparison that names an owner reads this set; rebuilding it per
    /// comparison was most of the pass on a large repository.
    reach: Mutex<BTreeMap<String, Arc<BTreeSet<String>>>>,
}

impl<'o, 'a> OwnerIndex<'o, 'a> {
    fn new<'owner: 'o>(
        owners: impl IntoIterator<Item = &'owner PythonOwner>,
        read_source: &'o (dyn Fn(&Path) -> Option<&'a str> + Sync),
    ) -> Self {
        let mut sites: BTreeMap<&str, Vec<&PythonOwner>> = BTreeMap::new();
        for owner in owners
            .into_iter()
            .filter(|owner| owner.owner_kind.is_some())
        {
            sites.entry(owner.name.as_str()).or_default().push(owner);
        }
        Self {
            sites,
            read_source,
            lines_by_file: Mutex::new(BTreeMap::new()),
            callees: Mutex::new(BTreeMap::new()),
            reach: Mutex::new(BTreeMap::new()),
        }
    }

    fn is_empty(&self) -> bool {
        self.sites.is_empty()
    }

    /// Whether `name` is a workspace owner.
    fn has_owner(&self, name: &str) -> bool {
        self.sites.contains_key(name)
    }

    fn has_rival(&self, name: &str) -> bool {
        self.sites.get(name).is_some_and(|sites| sites.len() > 1)
    }

    /// Resolve the function in the importing file's module scope. Only a
    /// repeated name needs its defining path carried through the call graph.
    fn imported_function(&self, import: &PythonImport, from: &Path) -> Option<String> {
        let sites = self.sites.get(import.imported.as_str())?;
        let mut matches = sites.iter().filter(|owner| {
            owner.owner_kind == Some(crate::domain::OwnerKind::Function)
                && owner.qualified_name == owner.name
                && super::import_source_module_matches_owner(import, owner, from)
        });
        let owner = matches.next()?;
        matches.next().is_none().then(|| {
            if sites.len() == 1 {
                owner.name.clone()
            } else {
                format!("{}::{}", super::normalized_path(&owner.file), owner.name)
            }
        })
    }

    /// The owner names the bodies of the owners called `name` call.
    fn callees_of(&self, name: &str) -> Arc<BTreeSet<String>> {
        if let Some(found) = self
            .callees
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
        {
            return Arc::clone(found);
        }
        let (file, short) = name
            .rsplit_once("::")
            .map_or((None, name), |(path, short)| (Some(Path::new(path)), short));
        let Some(sites) = self.sites.get(short) else {
            return Arc::default();
        };
        let mut callees = BTreeSet::new();
        for &owner in sites
            .iter()
            .filter(|owner| file.is_none_or(|f| owner.file == f))
        {
            let Some(lines) = self.lines_of(&owner.file) else {
                continue;
            };
            let first = owner.start_line.saturating_sub(1).min(lines.len());
            let last =
                (first + owner.end_line.saturating_sub(owner.start_line) + 1).min(lines.len());
            let body = lines[first..last].join("\n");
            for called in called_names(&body) {
                let mut bindings = owner.imports.iter().filter(|import| import.alias == called);
                if let Some(import) = bindings.next()
                    && !import.source_module.is_empty()
                    && (import.imported != called || self.has_rival(&called))
                {
                    if bindings.next().is_none()
                        && owner.module_callees.contains(&called)
                        && !owner
                            .class_facts
                            .module_rebound_names
                            .iter()
                            .any(|n| n == "*" || n == &called)
                    {
                        callees.extend(self.imported_function(import, &owner.file));
                    }
                } else if called != owner.name && self.has_owner(&called) {
                    callees.insert(called);
                }
            }
        }
        // Another thread may have read the same owner meanwhile; keep the one
        // entry so every caller shares it.
        let mut memo = self.callees.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(
            memo.entry(name.to_owned())
                .or_insert_with(|| Arc::new(callees)),
        )
    }

    /// The lines of `file`, split once.
    fn lines_of(&self, file: &'o Path) -> Option<Arc<Vec<&'a str>>> {
        if let Some(found) = self
            .lines_by_file
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(file)
        {
            return Some(Arc::clone(found));
        }
        let source = (self.read_source)(file)?;
        let lines = Arc::new(source.lines().collect::<Vec<_>>());
        let mut split = self
            .lines_by_file
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Some(Arc::clone(split.entry(file).or_insert(lines)))
    }

    /// Whether some owner in `from` reaches some owner in `to` through at
    /// most `MAX_FORWARD_DEPTH` calls (zero calls when they share a name).
    ///
    /// The breadth-first walk from a set reaches exactly the names within
    /// that distance of one of its members, so it is the union of the walks
    /// from each member, and each member's walk is computed once.
    fn reaches(&self, from: &BTreeSet<String>, to: &BTreeSet<String>) -> bool {
        from.iter()
            .any(|name| !to.is_disjoint(&self.reach_of(name)))
    }

    /// `name` and every owner it calls, transitively, up to
    /// `MAX_FORWARD_DEPTH` calls away.
    fn reach_of(&self, name: &str) -> Arc<BTreeSet<String>> {
        if let Some(found) = self
            .reach
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
        {
            return Arc::clone(found);
        }
        let mut reached = BTreeSet::from([name.to_string()]);
        let mut frontier = vec![name.to_string()];
        for _ in 0..MAX_FORWARD_DEPTH {
            let mut next = Vec::new();
            for name in &frontier {
                for callee in self.callees_of(name).iter() {
                    if reached.insert(callee.clone()) {
                        next.push(callee.clone());
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        let mut memo = self.reach.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(
            memo.entry(name.to_owned())
                .or_insert_with(|| Arc::new(reached)),
        )
    }
}

/// The names `text` calls: every identifier directly followed by `(`, outside
/// string literals and comments.
fn called_names(text: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for token in tokens(text) {
        if let Token::Ident { name, called, .. } = token
            && called
        {
            names.insert(name);
        }
    }
    names
}

enum Token {
    /// A dotted chain's final segment is the `name`; `chain` is the whole
    /// dotted path.
    Ident {
        name: String,
        called: bool,
        /// The whole dotted path the name ends.
        chain: String,
        /// The chain follows a `.` on something that is not a name (a string,
        /// call or subscript result), so its receiver is unknown.
        attr: bool,
    },
    Chain {
        name: String,
        literal_index: Option<String>,
    },
    /// A bracket opens; `call` is the chain (and its `attr` flag) it directly
    /// calls.
    Open {
        call: Option<(String, bool)>,
    },
    Close,
}

/// Identifier tokens of `text` (and dotted chains), skipping strings and
/// comments.
fn tokens(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut index = 0;
    let mut pending_call: Option<(String, bool)> = None;
    let is_start = |ch: char| ch.is_alphabetic() || ch == '_';
    let is_part = |ch: char| ch.is_alphanumeric() || ch == '_';
    while index < chars.len() {
        let ch = chars[index];
        if ch == '#' {
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
        } else if (ch == '"' || ch == '\'')
            && index > 0
            && chars[index - 1].is_alphabetic()
            && chars[index.saturating_sub(2)..index]
                .iter()
                .any(|prefix| matches!(prefix, 'f' | 'F'))
        {
            // An f-string's replacement fields are code: read its text as code
            // (fail-closed: prose inside it may name a call too).
            index += 1;
        } else if ch == '"' || ch == '\'' {
            // Skip a (possibly triple-quoted, possibly prefixed) string.
            let triple = chars.get(index + 1) == Some(&ch) && chars.get(index + 2) == Some(&ch);
            index += if triple { 3 } else { 1 };
            while index < chars.len() {
                if chars[index] == '\\' {
                    index += 2;
                } else if chars[index] == ch
                    && (!triple
                        || (chars.get(index + 1) == Some(&ch) && chars.get(index + 2) == Some(&ch)))
                {
                    index += if triple { 3 } else { 1 };
                    break;
                } else {
                    index += 1;
                }
            }
        } else if is_start(ch) && (index == 0 || !is_part(chars[index - 1])) {
            let attr = chars[..index]
                .iter()
                .rev()
                .find(|prev| !prev.is_whitespace())
                == Some(&'.');
            let mut chain = String::new();
            let last = loop {
                let start = index;
                while index < chars.len() && is_part(chars[index]) {
                    index += 1;
                }
                let segment: String = chars[start..index].iter().collect();
                chain.push_str(&segment);
                let mut look = index;
                while look < chars.len() && chars[look].is_whitespace() {
                    look += 1;
                }
                if chars.get(look) == Some(&'.')
                    && chars.get(look + 1).is_some_and(|next| is_start(*next))
                {
                    chain.push('.');
                    index = look + 1;
                    continue;
                }
                break segment;
            };
            let mut look = index;
            while look < chars.len() && chars[look].is_whitespace() {
                look += 1;
            }
            let called = chars.get(look) == Some(&'(');
            pending_call = called.then(|| (chain.clone(), attr));
            out.push(Token::Chain {
                name: chain.clone(),
                literal_index: (chars.get(look) == Some(&'['))
                    .then(|| literal_index(&chars[look + 1..]))
                    .flatten(),
            });
            out.push(Token::Ident {
                name: last,
                called,
                chain,
                attr,
            });
        } else {
            if matches!(ch, '(' | '[' | '{') {
                out.push(Token::Open {
                    call: if ch == '(' { pending_call.take() } else { None },
                });
            } else if matches!(ch, ')' | ']' | '}') {
                out.push(Token::Close);
            }
            if !ch.is_whitespace() {
                pending_call = None;
            }
            index += 1;
        }
    }
    out
}

/// A byte range of the file's source: `[start, end)`.
type Span = (u32, u32);

/// The text of `span` in `source` (empty when out of range, as
/// [`text_for_range`] reads it).
fn span_text(source: &str, (start, end): Span) -> &str {
    let start = (start as usize).min(source.len());
    let end = (end as usize).min(source.len());
    source.get(start..end).unwrap_or_default()
}

fn span_of(range: rustpython_parser::text_size::TextRange) -> Span {
    (u32::from(range.start()), u32::from(range.end()))
}

/// Candidate binding texts (as spans of the file's source), by the name a
/// test reads them under.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Bindings {
    has_indexed_writes: bool,
    by_name: BTreeMap<String, Vec<Span>>,
}

impl Bindings {
    fn add(&mut self, name: String, span: Span) {
        self.has_indexed_writes |= name.ends_with("[]");
        self.by_name.entry(name).or_default().push(span);
    }
}

/// What one file binds outside any test: module constants, and per class its
/// attributes and hook-assigned attributes. Texts are spans of the file's
/// source, so the source-fact pass can persist them beside the file's facts
/// and a warm run reads them without parsing the file again.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct FileBindings {
    module: Bindings,
    /// Class name to its attribute bindings (keys are `self.x`, `cls.x`,
    /// `Class.x`) and its base class names.
    classes: BTreeMap<String, (Bindings, Vec<String>)>,
    /// Every function in the file: name to its body statements' spans
    /// (read joined by newlines), so a same-file fixture or helper expands.
    functions: BTreeMap<String, Vec<Vec<Span>>>,
    /// Test function body assignments, by qualified test name.
    locals: BTreeMap<String, Bindings>,
}

/// A file's bindings: persisted by the source-fact pass, or read here.
enum Bindable<'b> {
    Stored(&'b FileBindings),
    Read(FileBindings),
}

impl Bindable<'_> {
    fn get(&self) -> &FileBindings {
        match self {
            Self::Stored(stored) => stored,
            Self::Read(read) => read,
        }
    }
}

impl FileBindings {
    pub(super) fn read(body: &[Stmt]) -> Self {
        let mut this = Self::default();
        collect_assigns(body, &mut this.module);
        this.walk(body, &mut Vec::new());
        this
    }

    fn walk(&mut self, body: &[Stmt], path: &mut Vec<String>) {
        for stmt in body {
            match stmt {
                Stmt::ClassDef(class) => {
                    let name = class.name.to_string();
                    let mut attrs = Bindings::default();
                    let mut own = Bindings::default();
                    collect_assigns(&class.body, &mut own);
                    for (attr, spans) in own.by_name {
                        for span in spans {
                            for receiver in ["self", "cls", name.as_str()] {
                                attrs.add(format!("{receiver}.{attr}"), span);
                            }
                            attrs.add(attr.clone(), span);
                        }
                    }
                    for member in &class.body {
                        let Stmt::FunctionDef(function) = member else {
                            continue;
                        };
                        if SETUP_HOOKS.contains(&function.name.as_str()) {
                            let mut hooked = Bindings::default();
                            collect_assigns(&function.body, &mut hooked);
                            // `cls.x` in a class hook is read as `self.x` by a test.
                            for (key, spans) in hooked.by_name {
                                let attr = key
                                    .strip_prefix("self.")
                                    .or_else(|| key.strip_prefix("cls."))
                                    .map(str::to_string);
                                for span in spans {
                                    match &attr {
                                        Some(attr) => {
                                            for receiver in ["self", "cls", name.as_str()] {
                                                attrs.add(format!("{receiver}.{attr}"), span);
                                            }
                                        }
                                        None => attrs.add(key.clone(), span),
                                    }
                                }
                            }
                        }
                    }
                    let bases: Vec<String> = class
                        .bases
                        .iter()
                        .filter_map(|base| match base {
                            Expr::Name(name) => Some(name.id.to_string()),
                            _ => None,
                        })
                        .collect();
                    let entry = self
                        .classes
                        .entry(name.clone())
                        .or_insert_with(|| (Bindings::default(), Vec::new()));
                    for (key, spans) in attrs.by_name {
                        for span in spans {
                            entry.0.add(key.clone(), span);
                        }
                    }
                    entry.1.extend(bases);
                    path.push(name);
                    self.walk(&class.body, path);
                    path.pop();
                }
                Stmt::FunctionDef(function) => {
                    let name = function.name.to_string();
                    self.record_function(&name, &function.body, path);
                }
                Stmt::AsyncFunctionDef(function) => {
                    let name = function.name.to_string();
                    self.record_function(&name, &function.body, path);
                }
                _ => {}
            }
        }
    }

    fn record_function(&mut self, name: &str, body: &[Stmt], path: &[String]) {
        let mut locals = Bindings::default();
        collect_assigns(body, &mut locals);
        let qualified = path
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(name))
            .collect::<Vec<_>>()
            .join(".");
        let slot = self.locals.entry(qualified).or_default();
        for (key, spans) in locals.by_name {
            for span in spans {
                slot.add(key.clone(), span);
            }
        }
        let spans = body.iter().map(|stmt| span_of(stmt.range())).collect();
        self.functions
            .entry(name.to_string())
            .or_default()
            .push(spans);
    }
}

/// Unadorned string and decimal index literals. Other spellings fall back to
/// every possible indexed write, including aliases such as `True` and `1`.
fn literal_index(chars: &[char]) -> Option<String> {
    let mut chars = chars
        .iter()
        .copied()
        .skip_while(|c| c.is_whitespace())
        .peekable();
    let first = *chars.peek()?;
    let key = if matches!(first, '\'' | '"') {
        chars.next();
        let value: String = chars.by_ref().take_while(|&c| c != first).collect();
        if !value
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ' '))
        {
            return None;
        }
        format!("str:{value}")
    } else {
        let mut digits = String::new();
        while chars.peek().is_some_and(char::is_ascii_digit) {
            digits.push(chars.next()?);
        }
        if digits.is_empty() {
            return None;
        }
        format!("int:{digits}")
    };
    (chars.find(|c| !c.is_whitespace()) == Some(']')).then_some(key)
}

fn elements(expr: &Expr) -> Option<&[Expr]> {
    match expr {
        Expr::Tuple(tuple) => Some(&tuple.elts),
        Expr::List(list) => Some(&list.elts),
        _ => None,
    }
}

/// Bind only the matching element of an unpacked literal when its arity is known.
fn bind_value(target: &Expr, value: &Expr, out: &mut Bindings) {
    if let (Some(targets), Some(values)) = (elements(target), elements(value))
        && targets.len() == values.len()
        && !targets
            .iter()
            .chain(values)
            .any(|e| matches!(e, Expr::Starred(_)))
    {
        for (target, value) in targets.iter().zip(values) {
            bind_value(target, value, out);
        }
    } else {
        bind_span(target, span_of(value.range()), out);
    }
}

fn bind_span(target: &Expr, span: Span, out: &mut Bindings) {
    match target {
        Expr::Name(name) => out.add(name.id.to_string(), span),
        Expr::Attribute(_) => {
            if let Some(name) = super::expr_full_name(target) {
                out.add(name, span);
            }
        }
        Expr::Subscript(subscript) => {
            let mut outer = subscript;
            while let Expr::Subscript(parent) = outer.value.as_ref() {
                outer = parent;
            }
            if let Some(base) = super::expr_full_name(&outer.value) {
                let key = match outer.slice.as_ref() {
                    Expr::Constant(c) => match &c.value {
                        ast::Constant::Str(value) => Some(format!("str:{value}")),
                        ast::Constant::Int(value) => Some(format!("int:{value}")),
                        _ => None,
                    },
                    _ => None,
                };
                // A whole-container read or an unknown index can see any write.
                out.add(format!("{base}[]"), span);
                out.add(format!("{base}[{}]", key.as_deref().unwrap_or("?")), span);
            }
        }
        Expr::Starred(starred) => bind_span(&starred.value, span, out),
        _ => {
            if let Some(parts) = elements(target) {
                for part in parts {
                    bind_span(part, span, out);
                }
            }
        }
    }
}

/// Every assignment in `stmts` (recursing through compound statements, not
/// into nested definitions) as target-path to right-hand-side span.
fn collect_assigns(stmts: &[Stmt], out: &mut Bindings) {
    for stmt in stmts {
        match stmt {
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    bind_value(target, &assign.value, out);
                }
            }
            Stmt::AnnAssign(assign) => {
                if let Some(value) = &assign.value {
                    bind_value(&assign.target, value, out);
                }
            }
            Stmt::AugAssign(assign) => {
                bind_span(&assign.target, span_of(assign.value.range()), out)
            }
            Stmt::For(stmt) => {
                bind_span(&stmt.target, span_of(stmt.iter.range()), out);
                collect_assigns(&stmt.body, out);
                collect_assigns(&stmt.orelse, out);
            }
            Stmt::If(stmt) => {
                collect_assigns(&stmt.body, out);
                collect_assigns(&stmt.orelse, out);
            }
            Stmt::While(stmt) => {
                collect_assigns(&stmt.body, out);
                collect_assigns(&stmt.orelse, out);
            }
            Stmt::With(stmt) => {
                for item in &stmt.items {
                    if let Some(vars) = &item.optional_vars {
                        bind_span(vars, span_of(item.context_expr.range()), out);
                    }
                }
                collect_assigns(&stmt.body, out);
            }
            Stmt::Try(stmt) => {
                collect_assigns(&stmt.body, out);
                collect_assigns(&stmt.orelse, out);
                collect_assigns(&stmt.finalbody, out);
                for handler in &stmt.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    collect_assigns(&handler.body, out);
                }
            }
            _ => {}
        }
    }
}

/// The bindings visible to one test.
struct TestScope<'a> {
    /// The test file's source and its bindings.
    file: Option<(&'a str, &'a FileBindings)>,
    test: &'a PythonTest,
    /// The test function's own assignments.
    locals: Option<&'a Bindings>,
    /// Attribute bindings of the test's class and its same-file bases, found
    /// once per test rather than on every name lookup.
    classes: Vec<&'a Bindings>,
    has_indexed_writes: bool,
}

impl<'a> TestScope<'a> {
    fn new(test: &'a PythonTest, file: Option<(&'a str, &'a FileBindings)>) -> Self {
        let mut classes = Vec::new();
        if let Some((_, file)) = file {
            let mut pending: Vec<String> = test
                .qualified_name
                .rsplit_once('.')
                .map(|(class, _)| class.rsplit('.').next().unwrap_or(class).to_string())
                .into_iter()
                .collect();
            let mut visited: BTreeSet<String> = BTreeSet::new();
            while let Some(class) = pending.pop() {
                if !visited.insert(class.clone()) {
                    continue;
                }
                if let Some((attrs, bases)) = file.classes.get(&class) {
                    classes.push(attrs);
                    pending.extend(bases.iter().cloned());
                }
            }
        }
        let locals = file.and_then(|(_, file)| file.locals.get(&test.qualified_name));
        let has_indexed_writes = locals.is_some_and(|b| b.has_indexed_writes)
            || file.is_some_and(|(_, f)| f.module.has_indexed_writes)
            || classes.iter().any(|b| b.has_indexed_writes);
        Self {
            has_indexed_writes,
            file,
            test,
            locals,
            classes,
        }
    }

    /// Whether the owner calls of one operand reach the other's.
    fn relates(
        &self,
        left: &str,
        right: &str,
        imports: &BTreeMap<String, String>,
        index: &OwnerIndex<'_, '_>,
    ) -> bool {
        let left_calls = self.owner_calls_of(left, imports, index);
        if left_calls.is_empty() {
            return false;
        }
        let right_calls = self.owner_calls_of(right, imports, index);
        if right_calls.is_empty() {
            return false;
        }
        index.reaches(&right_calls, &left_calls) || index.reaches(&left_calls, &right_calls)
    }

    /// The owner calls that are the root of the operand's value, directly or
    /// through any binding the value reads. A call inside the arguments of an
    /// owner call is an input of that call, not part of the value: it is
    /// neither a root nor expanded through bindings, so an input both sides
    /// read (`n = make_n(); assert f(n) == n * 2`) does not relate them.
    fn owner_calls_of(
        &self,
        operand: &str,
        imports: &BTreeMap<String, String>,
        index: &OwnerIndex<'_, '_>,
    ) -> BTreeSet<String> {
        let mut roots = BTreeSet::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut frontier = vec![operand.to_string()];
        for _ in 0..=MAX_EXPANSION_DEPTH {
            let mut next = Vec::new();
            for text in &frontier {
                let chains = self.scan(text, imports, index, &mut roots);
                for (chain, literal_index) in chains {
                    next.extend(self.expansions(&chain, literal_index.as_deref(), &mut seen));
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        roots
    }

    /// Add the owner calls at the root of `text` to `roots`; return the
    /// dotted chains read outside every owner call's arguments.
    fn scan(
        &self,
        text: &str,
        imports: &BTreeMap<String, String>,
        index: &OwnerIndex<'_, '_>,
        roots: &mut BTreeSet<String>,
    ) -> Vec<(String, Option<String>)> {
        let mut chains = Vec::new();
        let mut owner_args = false;
        // One entry per open bracket: whether it opened an owner call's args.
        let mut stack: Vec<bool> = Vec::new();
        let mut hidden = 0usize;
        for token in tokens(text) {
            match token {
                Token::Chain {
                    name,
                    literal_index,
                } if hidden == 0 => chains.push((name, literal_index)),
                Token::Ident {
                    name,
                    called: true,
                    chain,
                    attr,
                } if hidden == 0 => {
                    owner_args = self.add_call_owners(&name, &chain, attr, imports, index, roots);
                }
                Token::Open { call } => {
                    let owner_args = call.is_some() && hidden == 0 && owner_args;
                    hidden += usize::from(owner_args);
                    stack.push(owner_args);
                }
                Token::Close if stack.pop() == Some(true) => {
                    hidden -= 1;
                }
                Token::Close => {}
                _ => {}
            }
        }
        chains
    }

    /// A bare local can hold a callable reference. Keep its call role through
    /// simple name assignments without treating a reference used as data as a call.
    fn add_call_owners(
        &self,
        name: &str,
        chain: &str,
        attr: bool,
        imports: &BTreeMap<String, String>,
        index: &OwnerIndex<'_, '_>,
        roots: &mut BTreeSet<String>,
    ) -> bool {
        if attr || !self.locals.is_some_and(|b| b.by_name.contains_key(chain)) {
            if let Some(owner) = self.owner_of(name, chain, attr, imports, index) {
                roots.insert(owner);
                return true;
            }
            return false;
        }
        let mut found = false;
        let mut pending = vec![(name.to_owned(), chain.to_owned())];
        let mut seen = BTreeSet::new();
        for _ in 0..=MAX_EXPANSION_DEPTH {
            let mut next = Vec::new();
            for (name, chain) in pending {
                if !seen.insert(chain.clone()) {
                    continue;
                }
                if !attr
                    && let Some((source, _)) = self.file
                    && let Some(spans) = self.locals.and_then(|b| b.by_name.get(&chain))
                {
                    for span in spans {
                        let target = span_text(source, *span).trim();
                        if !target.is_empty()
                            && target.split('.').all(|part| {
                                let mut chars = part.chars();
                                chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
                                    && chars.all(|c| c.is_alphanumeric() || c == '_')
                            })
                        {
                            next.push((
                                target.rsplit('.').next().unwrap_or(target).to_owned(),
                                target.to_owned(),
                            ));
                        }
                    }
                } else if let Some(owner) = self.owner_of(&name, &chain, attr, imports, index) {
                    found = true;
                    roots.insert(owner);
                }
            }
            if next.is_empty() {
                break;
            }
            pending = next;
        }
        found
    }

    /// The workspace owner a call names, receiver-aware: a bare name or an
    /// imported/`self`/`cls` receiver resolves; a receiver of unknown type
    /// (`d.get(..)`, `''.join(..)`, `f(x).get(..)`) does not, unless the
    /// receiver was itself built by an owner call.
    fn owner_of(
        &self,
        name: &str,
        chain: &str,
        attr: bool,
        imports: &BTreeMap<String, String>,
        index: &OwnerIndex<'_, '_>,
    ) -> Option<String> {
        if attr {
            return None;
        }
        let first = chain.split('.').next().unwrap_or(chain);
        if chain.contains('.')
            && !imports.contains_key(first)
            && !matches!(first, "self" | "cls")
            && !self.built_by_owner(first, index)
        {
            return None;
        }
        if let Some(import) = self
            .test
            .imports
            .iter()
            .find(|import| import.alias == first)
        {
            if chain == first
                && !import.source_module.is_empty()
                && index.has_rival(&import.imported)
                && let Some(owner) = index.imported_function(import, &self.test.file)
            {
                return Some(owner);
            }
            if chain
                .strip_prefix(first)
                .is_some_and(|tail| tail.strip_prefix('.') == Some(name))
                && import.source_module.is_empty()
                && index.has_rival(name)
            {
                let member = PythonImport {
                    source_module: import.imported.clone(),
                    imported: name.to_owned(),
                    alias: name.to_owned(),
                };
                if let Some(owner) = index.imported_function(&member, &self.test.file) {
                    return Some(owner);
                }
            }
        }
        let resolved = imports
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_string());
        index.has_owner(&resolved).then_some(resolved)
    }

    /// Whether a name the test binds is assigned from a call of an owner.
    fn built_by_owner(&self, name: &str, index: &OwnerIndex<'_, '_>) -> bool {
        self.bound(name).iter().any(|text| {
            called_names(text)
                .iter()
                .any(|called| index.has_owner(called))
        })
    }

    /// The binding texts a dotted chain reads, longest bound prefix first.
    fn expansions(
        &self,
        chain: &str,
        literal_index: Option<&str>,
        seen: &mut BTreeSet<String>,
    ) -> Vec<String> {
        let mut found = Vec::new();
        let segments: Vec<&str> = chain.split('.').collect();
        for length in (1..=segments.len()).rev() {
            let key = segments[..length].join(".");
            if seen.insert(key.clone()) {
                found.extend(self.bound(&key));
            }
            if !self.has_indexed_writes {
                continue;
            }
            let index = if length == segments.len() {
                literal_index
            } else {
                None
            };
            let slots = match index {
                Some(index) => vec![format!("{key}[{index}]"), format!("{key}[?]")],
                None => vec![format!("{key}[]")],
            };
            for slot in slots {
                if seen.insert(slot.clone()) {
                    found.extend(self.bound(&slot));
                }
            }
        }
        found
    }

    fn bound(&self, key: &str) -> Vec<String> {
        let mut out = Vec::new();
        if let Some((source, file)) = self.file {
            let texts = |bindings: &Bindings| -> Vec<String> {
                bindings
                    .by_name
                    .get(key)
                    .into_iter()
                    .flatten()
                    .map(|span| span_text(source, *span).to_string())
                    .collect()
            };
            if let Some(locals) = self.locals {
                out.extend(texts(locals));
            }
            out.extend(texts(&file.module));
            // The test's class and its same-file bases.
            for attrs in &self.classes {
                out.extend(texts(attrs));
            }
            // A same-file fixture or helper read by name.
            if !key.contains('.') {
                out.extend(file.functions.get(key).into_iter().flatten().map(|spans| {
                    spans
                        .iter()
                        .map(|span| span_text(source, *span))
                        .collect::<Vec<_>>()
                        .join("\n")
                }));
            }
        }
        if !key.contains('.') {
            out.extend(
                self.test
                    .fixture_defs
                    .iter()
                    .filter(|fixture| fixture.name == key)
                    .map(|fixture| fixture.body_text.clone()),
            );
        }
        out
    }
}
