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
use super::related_tests::{PROTOCOL_ENTRIES, dunder_method_class};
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
    let files: BTreeMap<_, _> = wanted
        .into_par_iter()
        .map(|file| {
            let bindings = read_source(&file).and_then(|source| {
                let bindings = if let Some(stored) = stored_bindings(&file) {
                    Bindable::Stored(stored)
                } else {
                    Bindable::Read(FileBindings::read_file(&file, source)?)
                };
                let has_indexed_writes = bindings.get().has_indexed_writes();
                Some((
                    source,
                    bindings,
                    has_indexed_writes,
                    FileNames::read(source),
                ))
            });
            (file, bindings)
        })
        .collect();
    tests.par_iter_mut().for_each(|test| {
        if !test.assertions.iter().any(is_exact_comparison) {
            return;
        }
        let file = files.get(&test.file).and_then(Option::as_ref);
        let scope = TestScope::new(
            test,
            file.map(|(source, b, _, _)| (*source, b.get())),
            file.is_some_and(|(_, _, indexed, _)| *indexed),
            file.map(|(_, _, _, names)| names),
        );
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
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[(left, _), (right, _)]| (left.as_str(), right.as_str()))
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
    /// Owner name to its definitions.
    sites: BTreeMap<&'o str, Vec<&'o PythonOwner>>,
    /// Protocol dunder name (`__hash__`, `__len__`, ...) to the names of the
    /// workspace classes that define it.
    protocol_classes: BTreeMap<&'static str, BTreeSet<&'o str>>,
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
        let mut protocol_classes: BTreeMap<&'static str, BTreeSet<&str>> = BTreeMap::new();
        for owner in owners
            .into_iter()
            .filter(|owner| owner.owner_kind.is_some())
        {
            if let Some((_, dunder)) = PROTOCOL_ENTRIES
                .iter()
                .find(|(_, dunder)| *dunder == owner.name)
                && let Some(class) = dunder_method_class(owner)
            {
                protocol_classes
                    .entry(dunder)
                    .or_default()
                    .insert(class.rsplit('.').next().unwrap_or(class));
            }
            sites.entry(owner.name.as_str()).or_default().push(owner);
        }
        Self {
            sites,
            protocol_classes,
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

    /// The one workspace definition of a callable called `name`, when it is
    /// a method of a class whose last path segment is `class`: no other
    /// class and no function shares the name, so a call of it on an instance
    /// of that class runs this owner (#21738).
    fn sole_method_of(&self, name: &str, class: &str) -> Option<&'o PythonOwner> {
        let [owner] = self.sites.get(name).map(Vec::as_slice)? else {
            return None;
        };
        let owner_class = if owner.class_path.is_empty() {
            owner
                .qualified_name
                .rsplit_once('.')
                .map_or("", |(class, _)| class)
        } else {
            owner.class_path.as_str()
        };
        (matches!(
            owner.owner_kind,
            Some(crate::domain::OwnerKind::Method | crate::domain::OwnerKind::ClassMethod)
        ) && !owner_class.is_empty()
            && owner_class.rsplit('.').next() == Some(class))
        .then_some(*owner)
    }

    /// Whether exactly one workspace owner is called `name`.
    fn has_sole_site(&self, name: &str) -> bool {
        self.sites.get(name).is_some_and(|sites| sites.len() == 1)
    }

    fn has_rival(&self, name: &str) -> bool {
        self.sites.get(name).is_some_and(|sites| sites.len() > 1)
    }

    /// Resolve the function in the importing file's module scope. Only a
    /// repeated name needs its defining path carried through the call graph.
    fn imported_function(&self, import: &PythonImport, from: &Path) -> Option<String> {
        self.function_in_module(&import.imported, |owner| {
            super::import_source_module_matches_owner(import, owner, from)
        })
    }

    fn function_in_module(
        &self,
        name: &str,
        in_module: impl Fn(&PythonOwner) -> bool,
    ) -> Option<String> {
        let sites = self.sites.get(name)?;
        let mut matches = sites.iter().filter(|owner| {
            owner.owner_kind == Some(crate::domain::OwnerKind::Function)
                && owner.qualified_name == owner.name
                && in_module(owner)
        });
        let owner = matches.next()?;
        matches.next().is_none().then(|| {
            if sites.len() == 1 {
                owner.name.clone()
            } else {
                located(owner)
            }
        })
    }

    /// The dunder a builtin protocol entry runs (`hash` -> `__hash__`) and the
    /// workspace classes that define it; None when no workspace class does.
    fn protocol_entry(&self, builtin: &str) -> Option<(&'static str, &BTreeSet<&'o str>)> {
        let (_, dunder) = PROTOCOL_ENTRIES
            .iter()
            .find(|(entry, _)| *entry == builtin)?;
        self.protocol_classes
            .get(dunder)
            .map(|classes| (*dunder, classes))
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
            for (called, dotted) in body_calls(&body) {
                // An unplaced callee keeps the bare name, which stands for
                // every definition of it (`holds`).
                let placed = if dotted {
                    None
                } else {
                    self.placed_callee(owner, &called)
                };
                if let Some(target) = placed {
                    callees.insert(target);
                } else if self.has_owner(&called) {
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

    /// The one function a bare call of `called` in `owner`'s body runs, when
    /// the module's own bindings settle it.
    fn placed_callee(&self, owner: &PythonOwner, called: &String) -> Option<String> {
        if !owner.module_callees.contains(called) {
            return None;
        }
        let mut bindings = owner
            .imports
            .iter()
            .filter(|import| &import.alias == called);
        if let Some(import) = bindings.next()
            && !import.source_module.is_empty()
            && (&import.imported != called || self.has_rival(called))
        {
            let rebound = &owner.class_facts.module_rebound_names;
            if bindings.next().is_some() || rebound.iter().any(|n| n == "*" || n == called) {
                return None;
            }
            return self.imported_function(import, &owner.file);
        }
        if !self.has_rival(called) {
            return None;
        }
        self.function_in_module(called, |other| other.file == owner.file)
    }

    /// Whether `reached` holds the owner `name`. A bare name stands for every
    /// definition of it, a `path::name` for one.
    fn holds(&self, reached: &BTreeSet<String>, name: &str) -> bool {
        reached.contains(name)
            || match name.rsplit_once("::") {
                Some((_, short)) => reached.contains(short),
                None => self.sites.get(name).is_some_and(|sites| {
                    sites.len() > 1 && sites.iter().any(|site| reached.contains(&located(site)))
                }),
            }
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
        from.iter().any(|name| {
            let reached = self.reach_of(name);
            to.iter().any(|target| self.holds(&reached, target))
        })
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

/// The root of a method call known to run on an instance of the owner's
/// class. It is no owner name, so it relates only to another such call of
/// the same method: a call resolved by bare name on the other side (an
/// imported `statistics.mean`, a `self.ref.mean()`) may be an independent
/// reference and keeps its credit (#21738).
fn instance_root(method: &str) -> String {
    format!("{method}@instance")
}

/// The identifier words of `line`.
fn words(line: &str) -> impl Iterator<Item = &str> {
    line.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|word| !word.is_empty())
}

/// The callee of `text` when the text is one call and nothing else
/// (`K(1, cap=2)`, `ver.K()`).
fn whole_call_callee(text: &str) -> Option<&str> {
    let text = text.trim();
    let open = text.find('(')?;
    let callee = &text[..open];
    let is_name = !callee.is_empty()
        && callee.split('.').all(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .is_some_and(|ch| ch.is_alphabetic() || ch == '_')
                && chars.all(|ch| ch.is_alphanumeric() || ch == '_')
        });
    let mut depth = 0usize;
    let mut closes_at_end = false;
    let mut quote = None;
    let mut escaped = false;
    for (at, ch) in text[open..].char_indices() {
        let at = at + open;
        if let Some(close) = quote {
            // Brackets inside a string literal open nothing.
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == close {
                quote = None;
            }
            continue;
        }
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    closes_at_end = at + ch.len_utf8() == text.len();
                    break;
                }
            }
            '"' | '\'' => quote = Some(ch),
            '#' => return None,
            _ => {}
        }
    }
    (is_name && closes_at_end).then_some(callee)
}

/// The class constructed right before a `.method(` whose receiver is a call
/// result: the callee of the call that the tokens end with (`K(1).`), when
/// that callee is a plain name.
fn constructed_receiver(before: &[Token], method: &str) -> Option<String> {
    // The method's own `Chain` token precedes its `Ident`. A longer chain
    // (`K().log.count`) calls the method of an attribute, not of the class.
    let mut rest = before;
    if let [head @ .., Token::Chain { name, .. }] = rest {
        if name != method {
            return None;
        }
        rest = head;
    }
    let [head @ .., Token::Close] = rest else {
        return None;
    };
    let mut depth = 1usize;
    for token in head.iter().rev() {
        match token {
            Token::Close => depth += 1,
            Token::Open { call } => {
                depth -= 1;
                if depth == 0 {
                    return match call {
                        Some((chain, false)) => Some(chain.clone()),
                        _ => None,
                    };
                }
            }
            _ => {}
        }
    }
    None
}

/// One definition of a name that several files define.
fn located(owner: &PythonOwner) -> String {
    format!("{}::{}", super::normalized_path(&owner.file), owner.name)
}

/// The names an owner's source calls, each with whether the call is made on
/// something (`demo.f(v)`). The `f` of a `def f(` line is not a call.
fn body_calls(text: &str) -> BTreeSet<(String, bool)> {
    let mut calls = BTreeSet::new();
    let mut defines = false;
    for token in tokens(text) {
        // Each name comes as a chain and then as an identifier.
        let Token::Ident {
            name,
            called,
            chain,
            attr,
        } = token
        else {
            continue;
        };
        let keyword = matches!(name.as_str(), "def" | "class");
        if called && !defines {
            let dotted = attr || chain != name;
            calls.insert((name, dotted));
        }
        defines = keyword;
    }
    calls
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
        literal_indices: Vec<String>,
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
    let is_part = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
                literal_indices: literal_indices(&chars[look..]),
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
    by_name: BTreeMap<String, Vec<Span>>,
}

impl Bindings {
    fn add(&mut self, name: String, span: Span) {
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
    /// The text the spans point into, when it is not the file as written: a
    /// helper call read as the helper's statements binds names in the test.
    #[serde(default)]
    inlined: Option<String>,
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
    /// Computed once for a test file, including when its bindings came from disk.
    fn has_indexed_writes(&self) -> bool {
        std::iter::once(&self.module)
            .chain(self.locals.values())
            .chain(self.classes.values().map(|(attrs, _)| attrs))
            .any(|bindings| bindings.by_name.keys().any(|key| key.ends_with("[]")))
    }

    /// The bindings of a test file whose helper calls were written out as
    /// `text`, which parses as `body`.
    pub(super) fn read_inlined(body: &[Stmt], text: String) -> Self {
        Self {
            inlined: Some(text),
            ..Self::read(body)
        }
    }

    /// The bindings of the file as its tests were extracted from it.
    fn read_file(file: &Path, source: &str) -> Option<Self> {
        let Mod::Module(module) = parse_module_result(file, source).ok()? else {
            return None;
        };
        if super::is_test_file(file)
            && let Some(text) = super::helper_inline::inline_test_helpers(source, &module.body)
            && let Ok(Mod::Module(inlined)) = parse_module_result(file, &text)
        {
            return Some(Self::read_inlined(&inlined.body, text));
        }
        Some(Self::read(&module.body))
    }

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

    /// The assignments written in the body of an inherited `test`. The test is
    /// named after the class that runs it, so the method that writes the body
    /// is found by where it stands in this file.
    fn inherited_locals(&self, source: &str, test: &PythonTest) -> Vec<&Bindings> {
        // By lines: `source` may hold a helper's statements where the test
        // keeps the call, which changes offsets but no line number.
        let first = test.line.saturating_sub(1);
        let mut lines = source.split_inclusive('\n').map(str::len);
        let start: usize = lines.by_ref().take(first).sum();
        let length: usize = lines.take(test.body_text.lines().count()).sum();
        let body = start..start + length;
        self.locals
            .iter()
            .filter(|(qualified, locals)| {
                qualified
                    .rsplit_once('.')
                    .is_some_and(|(_, member)| member == test.name)
                    && locals
                        .by_name
                        .values()
                        .flatten()
                        .any(|(at, _)| body.contains(&(*at as usize)))
            })
            .map(|(_, locals)| locals)
            .collect()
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
fn literal_indices(mut chars: &[char]) -> Vec<String> {
    fn trim(chars: &[char]) -> &[char] {
        &chars[chars.iter().take_while(|c| c.is_whitespace()).count()..]
    }
    let mut keys = Vec::new();
    while let Some(after_open) = trim(chars).strip_prefix(&['[']) {
        let input = trim(after_open);
        let Some((&first, rest)) = input.split_first() else {
            break;
        };
        let (key, tail) = if matches!(first, '\'' | '"') {
            let Some(end) = rest.iter().position(|&c| c == first || c == '\\') else {
                break;
            };
            if rest[end] != first {
                break;
            }
            let value: String = rest[..end].iter().collect();
            (format!("str:{value}"), &rest[end + 1..])
        } else {
            let end = input.iter().take_while(|c| c.is_ascii_digit()).count();
            if end == 0 {
                break;
            }
            let digits: String = input[..end].iter().collect();
            let digits = digits.trim_start_matches('0');
            let digits = if digits.is_empty() { "0" } else { digits };
            (format!("int:{digits}"), &input[end..])
        };
        let Some(after_close) = trim(tail).strip_prefix(&[']']) else {
            break;
        };
        keys.push(key);
        chars = after_close;
    }
    keys
}

/// Length-prefix a literal so a string containing brackets cannot coincide
/// with another path, the unknown-index marker, or the whole-container marker.
fn push_index(path: &mut String, key: &str) {
    use std::fmt::Write;
    let _ = write!(path, "[{}:{key}]", key.len());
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
            let mut indices = vec![subscript.slice.as_ref()];
            let mut value = subscript.value.as_ref();
            while let Expr::Subscript(parent) = value {
                indices.push(parent.slice.as_ref());
                value = parent.value.as_ref();
            }
            if let Some(mut path) = super::expr_full_name(value) {
                for index in indices.into_iter().rev() {
                    out.add(format!("{path}[]"), span);
                    match index {
                        Expr::Constant(c) if let ast::Constant::Str(s) = &c.value => {
                            push_index(&mut path, &format!("str:{s}"));
                        }
                        Expr::Constant(c) if let ast::Constant::Int(n) = &c.value => {
                            push_index(&mut path, &format!("int:{n}"));
                        }
                        _ => {
                            path.push_str("[?]");
                            break;
                        }
                    }
                }
                out.add(path, span);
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
    locals: Vec<&'a Bindings>,
    /// Attribute bindings of the test's class and its same-file bases, found
    /// once per test rather than on every name lookup.
    classes: Vec<&'a Bindings>,
    has_indexed_writes: bool,
    /// Names the file may bind in ways the bindings do not record.
    names: Option<&'a FileNames>,
}

/// Names of one test file that a receiver or class reading must not trust
/// (#21738), read once per file.
struct FileNames {
    /// Every word of a line that holds a walrus, `global`, `nonlocal`,
    /// `case`, `as`, `for`, `import` or `del`: such a line may bind the name
    /// to something no assignment shows.
    rebound: BTreeSet<String>,
    /// Names of the file's `class` and `def` statements, at any depth.
    defined: BTreeSet<String>,
}

impl FileNames {
    fn read(source: &str) -> Self {
        const BINDERS: [&str; 7] = ["global", "nonlocal", "case", "as", "for", "import", "del"];
        let mut rebound = BTreeSet::new();
        let mut defined = BTreeSet::new();
        for line in source.lines() {
            let mut found = words(line);
            if matches!(found.next(), Some("class" | "def"))
                && let Some(name) = found.next()
            {
                defined.insert(name.to_owned());
            }
            if line.contains(":=") || words(line).any(|word| BINDERS.contains(&word)) {
                rebound.extend(words(line).map(str::to_owned));
            }
        }
        Self { rebound, defined }
    }
}

impl<'a> TestScope<'a> {
    fn new(
        test: &'a PythonTest,
        file: Option<(&'a str, &'a FileBindings)>,
        has_indexed_writes: bool,
        names: Option<&'a FileNames>,
    ) -> Self {
        // The bindings may point into the text with helper calls written out.
        let file = file.map(|(source, file)| (file.inlined.as_deref().unwrap_or(source), file));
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
        let locals = file
            .map(|(source, file)| {
                // A test read through a subclass in another module is written
                // under its mixin's name here, whatever this file binds to
                // the subclass's name.
                if test.collected_from.is_none()
                    && let Some(own) = file.locals.get(&test.qualified_name)
                {
                    return vec![own];
                }
                file.inherited_locals(source, test)
            })
            .unwrap_or_default();
        Self {
            has_indexed_writes,
            file,
            test,
            locals,
            classes,
            names,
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
                for (chain, indices) in chains {
                    next.extend(self.expansions(&chain, &indices, &mut seen));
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
    ) -> Vec<(String, Vec<String>)> {
        let mut chains = Vec::new();
        let mut owner_args = false;
        // One entry per open bracket: whether it opened an owner call's args.
        let mut stack: Vec<bool> = Vec::new();
        let mut hidden = 0usize;
        let tokens = tokens(text);
        for (position, token) in tokens.iter().enumerate() {
            match token {
                Token::Chain {
                    name,
                    literal_indices,
                } if hidden == 0 => chains.push((name.clone(), literal_indices.clone())),
                Token::Ident {
                    name,
                    called: true,
                    chain,
                    attr,
                } if hidden == 0 => {
                    owner_args = self.add_call_owners(name, chain, *attr, imports, index, roots);
                    if !owner_args
                        && *attr
                        && let Some(class) = constructed_receiver(&tokens[..position], name)
                        && self.constructs_class_of(&class, name, index)
                    {
                        // `K().size()`: the method of the class built inline.
                        roots.insert(instance_root(name));
                        owner_args = true;
                    }
                    if !owner_args
                        && let Some(dunder) = self.protocol_entry_owner(
                            name,
                            chain,
                            *attr,
                            &tokens[position + 1..],
                            imports,
                            index,
                        )
                    {
                        roots.insert(dunder.to_string());
                    }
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

    /// The owner dunder a builtin protocol entry runs on its argument
    /// (#17849): `hash(v)` runs `type(v).__hash__`, so
    /// `hash(v) == hash(Ver("1.0"))` relates `Ver.__hash__` to itself the way
    /// `f(a) == f(b)` relates `f`, and a uniform change to it cancels out.
    ///
    /// The entry counts only when static evidence places an instance of a
    /// workspace class that defines the dunder in the argument: the class is
    /// constructed inline (`hash(Ver("1.0"))`) or a name the argument reads is
    /// bound from its construction (`v = Ver("1.0")`). `len(cache) ==
    /// len(expected)` with `expected` a plain list keeps its credit. `rest`
    /// is the token stream after the builtin's name.
    fn protocol_entry_owner(
        &self,
        name: &str,
        chain: &str,
        attr: bool,
        rest: &[Token],
        imports: &BTreeMap<String, String>,
        index: &OwnerIndex<'_, '_>,
    ) -> Option<&'static str> {
        if attr || chain != name {
            return None;
        }
        let (dunder, classes) = index.protocol_entry(name)?;
        // The builtin itself: not imported, not rebound by the test, its
        // class or its module.
        if imports.contains_key(name) || !self.bound(name).is_empty() {
            return None;
        }
        let constructs = |called: &str| {
            let resolved = imports.get(called).map_or(called, String::as_str);
            classes.contains(resolved)
        };
        let mut depth = 0usize;
        for token in rest {
            match token {
                Token::Open { .. } => depth += 1,
                Token::Close => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return None;
                    }
                }
                Token::Ident {
                    name, called: true, ..
                } if constructs(name) => return Some(dunder),
                Token::Chain { name: read, .. } => {
                    let first = read.split('.').next().unwrap_or(read);
                    if self
                        .bound(first)
                        .iter()
                        .any(|text| called_names(text).iter().any(|called| constructs(called)))
                    {
                        return Some(dunder);
                    }
                }
                _ => {}
            }
        }
        None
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
        if attr || !self.locals.iter().any(|b| b.by_name.contains_key(chain)) {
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
                    && self.locals.iter().any(|b| b.by_name.contains_key(&chain))
                {
                    for span in self
                        .locals
                        .iter()
                        .filter_map(|b| b.by_name.get(&chain))
                        .flatten()
                    {
                        let target = span_text(source, *span).trim();
                        if !target.is_empty()
                            && target.split('.').all(|part| {
                                let mut chars = part.chars();
                                chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
                                    && chars.all(|c| crate::analysis::is_name_letter(c) || c == '_')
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
            // `k.size()` with `k = K()`: the receiver is an instance of the
            // one workspace class that defines the method (#21738).
            let on_instance = chain
                .strip_prefix(first)
                .and_then(|tail| tail.strip_prefix('.'))
                == Some(name)
                && self.built_as_instance_with(first, name, index);
            return on_instance.then(|| instance_root(name));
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

    /// Whether every binding of `receiver` the test can read is one whole
    /// construction `Class(...)` of the sole workspace class that defines the
    /// method `method`, and nothing else can bind the name: it is no
    /// parameter of the test, and the file holds no walrus, `global`, `match`
    /// capture, `as`, `for` or import of it.
    fn built_as_instance_with(
        &self,
        receiver: &str,
        method: &str,
        index: &OwnerIndex<'_, '_>,
    ) -> bool {
        // Most dotted calls name no workspace method: decide those first.
        if !index.has_sole_site(method)
            || self.test.fixtures.iter().any(|fixture| fixture == receiver)
            || self.names.is_none_or(|names| {
                names.rebound.contains(receiver) || names.defined.contains(receiver)
            })
        {
            return false;
        }
        // The test may use the receiver for nothing but its construction and
        // calls of the method: a mutation between two calls (`s.push(1)`)
        // makes a before-and-after comparison that does discriminate.
        let call = format!(".{method}(");
        let only_calls = self.test.body_text.lines().all(|line| {
            let binds = line
                .trim_start()
                .strip_prefix(receiver)
                .is_some_and(|rest| rest.trim_start().starts_with('=') && !rest.contains("=="));
            line.match_indices(receiver).all(|(at, _)| {
                let before = line[..at].chars().next_back();
                let after = &line[at + receiver.len()..];
                let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
                before.is_some_and(is_word)
                    || after.chars().next().is_some_and(is_word)
                    || (binds
                        && line.trim_start().starts_with(receiver)
                        && at == line.len() - line.trim_start().len())
                    || (before != Some('.') && after.starts_with(&call))
            })
        });
        if !only_calls {
            return false;
        }
        let bound = self.bound(receiver);
        !bound.is_empty()
            && bound.iter().all(|text| {
                whole_call_callee(text)
                    .is_some_and(|class| self.constructs_class_of(class, method, index))
            })
    }

    /// Whether the callee `class` (`K`, `ver.K`) names, through the test's
    /// imports, the sole workspace class that defines the method `method`.
    /// The name must come from one import of the owner's own module and be
    /// bound by nothing else in the test file: a same-named class of another
    /// module, a class the test file defines, or a rebound name is another
    /// class.
    fn constructs_class_of(&self, class: &str, method: &str, index: &OwnerIndex<'_, '_>) -> bool {
        let (first, last) = match class.split_once('.') {
            Some((first, rest)) if !rest.contains('.') => (first, rest),
            Some(_) => return false,
            None => (class, class),
        };
        let mut imports = self
            .test
            .imports
            .iter()
            .filter(|import| import.alias == first);
        let (Some(import), None) = (imports.next(), imports.next()) else {
            return false;
        };
        if !index.has_sole_site(method) || self.test.fixtures.iter().any(|fixture| fixture == first)
        {
            return false;
        }
        // Without the file's text no shadowing can be ruled out.
        let shadowed = !self.bound(first).is_empty()
            || self.names.is_none_or(|names| names.defined.contains(first));
        if shadowed {
            return false;
        }
        let (imported, member) = if first == class {
            (import.imported.as_str(), import.clone())
        } else if import.source_module.is_empty() {
            (
                last,
                PythonImport {
                    source_module: import.imported.clone(),
                    imported: last.to_owned(),
                    alias: last.to_owned(),
                },
            )
        } else {
            return false;
        };
        index.sole_method_of(method, imported).is_some_and(|owner| {
            super::import_source_module_matches_owner(&member, owner, &self.test.file)
        })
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
        indices: &[String],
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
            let mut slot = key;
            let mut read_slot = |slot: String| {
                if seen.insert(slot.clone()) {
                    found.extend(self.bound(&slot));
                }
            };
            if length == segments.len() {
                for index in indices {
                    read_slot(format!("{slot}[?]"));
                    push_index(&mut slot, index);
                    read_slot(slot.clone());
                }
            }
            read_slot(format!("{slot}[]"));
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
            for locals in &self.locals {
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
