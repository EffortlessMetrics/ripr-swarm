//! #20854: an equality whose expected side reads something the same diff
//! changes. The test compares two values the diff moved, so it may hold
//! before and after, and it neither pins the owner nor confirms the change.
//!
//! The reading follows names from the expected operand: a test binding, a
//! constant, a function body, a `use .. as` in the test file, up to
//! [`DEPTH`] steps. A method call names no type here and is not followed, so
//! it keeps today's reading, as do a literal and a name that did not move.

use super::super::owner_value::ClosedChange;
use super::{calls_owner, equality_operands};
use crate::analysis::classify::owner_pin::{
    constant_scope, expected_operand_value, receiver_let_bindings, single_constant_value,
};
use crate::analysis::diff::moved_declarations::MovedDeclarations;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionContainer, FunctionSummary, RustIndex, TestSummary};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

const DEPTH: usize = 4;

/// The owner's guard-line change used to test whether an `Err(CONST)` expected
/// side still discriminates an `Ok`/`Err` flip at the probe.
#[derive(Clone, Copy)]
pub(in crate::analysis) struct OwnerGuardChange<'a> {
    pub sole_line: Option<&'a str>,
    pub line: usize,
    pub old_body: Option<&'a str>,
}

/// Same-named functions followed for one call; past it the name is unread.
const CANDIDATES: usize = 4;

/// One name a text mentions outside a method call or field read.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Mention {
    qualifier: Option<String>,
    name: String,
    called: bool,
    is_macro: bool,
}

struct Reader<'a> {
    shared: &'a MovedExpectations,
    index: &'a RustIndex,
    test: &'a TestSummary,
    owner: &'a FunctionSummary,
    guard_change: OwnerGuardChange<'a>,
    /// The names already read, each with its `in_test` and steps left. Steps
    /// only go down, so a repeat has its answer and the answer was no.
    seen: BTreeSet<(Mention, bool, usize)>,
}

/// The `use path as name` renames of one file, by name.
type Renames = Arc<BTreeMap<String, String>>;

/// The test's and the owner's files, which decide the constants in scope, the
/// owner's name and the call asked about, with the steps left.
type CallKey = (PathBuf, PathBuf, String, Mention, usize);

/// The declarations one diff moves, with the answers a run already has.
#[derive(Clone, Debug, Default)]
pub(in crate::analysis) struct MovedExpectations {
    moved: MovedDeclarations,
    calls: Arc<Mutex<BTreeMap<CallKey, bool>>>,
    renames: Arc<Mutex<BTreeMap<PathBuf, Renames>>>,
    file_constants: file_constants::FileConstants,
    /// Where the index holds the functions of each name.
    named: Arc<OnceLock<BTreeMap<String, Vec<usize>>>>,
}

impl MovedExpectations {
    pub(in crate::analysis) fn new(moved: MovedDeclarations) -> Self {
        Self {
            moved,
            ..Self::default()
        }
    }

    /// Whether the side of the equality `text` that the owner does not compute
    /// depends on a declaration the diff moves.
    pub(in crate::analysis) fn expected_side_moves(
        &self,
        index: &RustIndex,
        test: &TestSummary,
        text: &str,
        owner: &FunctionSummary,
        guard_change: OwnerGuardChange<'_>,
    ) -> bool {
        if self.moved.is_empty() {
            return false;
        }
        let equality = text.replacen("assert_ne!", "assert_eq!", 1);
        let Some([left, right]) = equality_operands(&equality) else {
            return false;
        };
        let free_owner = matches!(
            owner.item.container,
            FunctionContainer::Free | FunctionContainer::Local
        );
        let holds_owner = |operand: &str| {
            calls_owner(operand, &owner.name, free_owner)
                || expected_operand_value(index, test, operand, owner)
                    .is_some_and(|value| calls_owner(&value, &owner.name, free_owner))
        };
        let mut reader = Reader {
            shared: self,
            index,
            test,
            owner,
            guard_change,
            seen: BTreeSet::new(),
        };
        let moves =
            |reader: &mut Reader<'_>, operand: &str| reader.moves(operand, None, true, DEPTH);
        let expected_moves = |reader: &mut Reader<'_>, expected: &str, owner_operand: &str| {
            if !moves(reader, expected) {
                return false;
            }
            !reader.moved_err_payload_exempt(expected, owner_operand)
        };
        match (holds_owner(&left), holds_owner(&right)) {
            (true, false) => expected_moves(&mut reader, &right, &left),
            (false, true) => expected_moves(&mut reader, &left, &right),
            (true, true) => false,
            // Neither names the owner. A side that moves may be the one that
            // observes it (`shipping(20)`, a caller), so the other side must
            // move too or read an effect (`cart.total`).
            (false, false) => {
                let left_moves = moves(&mut reader, &left);
                reader.seen.clear();
                let right_moves = moves(&mut reader, &right);
                match (left_moves, right_moves) {
                    (true, true) => true,
                    (true, false) => reads_effect(&right),
                    (false, true) => reads_effect(&left),
                    (false, false) => false,
                }
            }
        }
    }

    fn renames_in(&self, file: &Path, source: &str) -> Renames {
        if let Ok(known) = self.renames.lock()
            && let Some(renames) = known.get(file)
        {
            return Arc::clone(renames);
        }
        let renames = Arc::new(use_renames(source));
        if let Ok(mut known) = self.renames.lock() {
            known.insert(file.to_path_buf(), Arc::clone(&renames));
        }
        renames
    }
}

/// Whether `operand` is read off a value the test holds: `cart.total`,
/// `log.len()`, never a literal or a bare name.
/// The `const` name when `text` is only `Err(name)` or `Err::<..>(name)`.
fn bare_err_const_name(text: &str) -> Option<String> {
    let masked = mask_comments_and_strings(text);
    let trimmed = masked.trim();
    let rest = trimmed.strip_prefix("Err")?;
    let rest = rest.trim_start();
    let after_turbofish = if let Some(after_type) = rest.strip_prefix("::<") {
        after_type
            .split_once('>')
            .map(|(_, tail)| tail.trim_start())?
    } else {
        rest
    };
    let inner = after_turbofish.strip_prefix('(')?.strip_suffix(')')?.trim();
    if inner.is_empty()
        || !inner.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        || inner.contains("::")
    {
        return None;
    }
    Some(inner.to_string())
}

/// Whether `text` mentions no item names other than `only`.
#[cfg(test)]
fn expected_depends_only_on_item(only: &str, text: &str) -> bool {
    mentions(text)
        .into_iter()
        .all(|mention| mention.name == only || result_wrapper(&mention.name))
}

/// No moved declaration in `text` other than the bare constant `name`.
fn only_moved_name_is_const(name: &str, text: &str, moved: &MovedDeclarations) -> bool {
    !mentions(text).into_iter().any(|mention| {
        if mention.name == name || result_wrapper(&mention.name) {
            return false;
        }
        if let Some(ty) = mention.qualifier.as_deref().filter(|id| is_type(id)) {
            moved.associated(ty, &mention.name)
        } else if mention.name.starts_with(|c: char| c.is_ascii_uppercase()) {
            moved.item(&mention.name)
        } else {
            false
        }
    })
}

fn result_wrapper(name: &str) -> bool {
    matches!(name, "Ok" | "Err" | "Some" | "None")
}

/// A call of `owner` inside `operand`, when it is the call ripr reads.
fn owner_call_expression(operand: &str, owner: &str) -> Option<String> {
    let masked = mask_comments_and_strings(operand);
    let place = strip_outer_parens(masked.trim());
    let rest = place.strip_prefix(owner)?;
    if !rest.starts_with('(') {
        return None;
    }
    let close = parenthesis_span(rest)?;
    if close + 1 != rest.len() || owner.len() + rest.len() != place.len() {
        return None;
    }
    Some(place.to_string())
}

fn strip_outer_parens(text: &str) -> &str {
    let mut current = text.trim();
    while let Some(inner) = peel_one_paren_pair(current) {
        current = inner.trim();
    }
    current
}

/// The inside of `text` when it is a single `(...)` group, else `None`.
fn peel_one_paren_pair(text: &str) -> Option<&str> {
    if !text.starts_with('(') {
        return None;
    }
    let mut depth = 0i32;
    for (at, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let ends = at + ch.len_utf8() == text.len();
                    let inner: &str = text.get(1..at).unwrap_or_default();
                    return ends.then_some(inner);
                }
            }
            _ => {}
        }
    }
    None
}

fn parenthesis_span(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn reads_effect(operand: &str) -> bool {
    let masked = mask_comments_and_strings(operand);
    let place = masked.trim_start_matches(['&', '*', '(', ' ']);
    place.starts_with(|c: char| c.is_lowercase() || c == '_') && place.contains('.')
}

impl Reader<'_> {
    /// A moved `const` inside bare `Err(CONST)` does not move the expected side
    /// when the owner call's result flips between `Ok` and `Err` at the test.
    fn moved_err_payload_exempt(&self, expected: &str, owner_operand: &str) -> bool {
        let Some(const_name) = bare_err_const_name(expected) else {
            return false;
        };
        if !self.shared.moved.item(&const_name) {
            return false;
        }
        if !only_moved_name_is_const(&const_name, expected, &self.shared.moved) {
            return false;
        }
        let Some(owner_call) = owner_call_expression(owner_operand, &self.owner.name) else {
            return false;
        };
        self.err_boundary_closed_change()
            .is_some_and(|change| change.ok_err_discriminant_flips(&self.owner.name, &owner_call))
    }

    fn err_boundary_closed_change(&self) -> Option<ClosedChange> {
        if let Some(old_body) = self.guard_change.old_body {
            return ClosedChange::from_owner_versions(old_body, &self.owner.body, &self.owner.name);
        }
        let old_line = self.guard_change.sole_line?;
        let line_idx = self.guard_change.line.checked_sub(self.owner.start_line)?;
        let mut lines: Vec<&str> = self.owner.body.lines().collect();
        *lines.get_mut(line_idx)? = old_line;
        ClosedChange::from_owner_versions(&lines.join("\n"), &self.owner.body, &self.owner.name)
    }

    /// Whether `text` depends on a moved name. `own_type` is what `Self`
    /// stands for; `in_test` texts may name the test's bindings and imports.
    fn moves(&mut self, text: &str, own_type: Option<&str>, in_test: bool, depth: usize) -> bool {
        mentions(text).into_iter().any(|mut mention| {
            if mention.qualifier.as_deref() == Some("Self") {
                mention.qualifier = own_type.map(str::to_string);
            }
            self.mention_moves(&mention, in_test, depth)
        })
    }

    fn mention_moves(&mut self, mention: &Mention, in_test: bool, depth: usize) -> bool {
        if mention.name == self.owner.name || !self.seen.insert((mention.clone(), in_test, depth)) {
            return false;
        }
        if mention.is_macro {
            return self.shared.moved.macro_rules(&mention.name);
        }
        let ty = mention.qualifier.as_deref().filter(|name| is_type(name));
        // A lower-case name that is not called is a local, not an item.
        let names_item = mention.called
            || mention.qualifier.is_some()
            || mention.name.starts_with(|c: char| c.is_ascii_uppercase());
        // A name the test binds, or its file declares or renames, hides the
        // workspace item of that name.
        if in_test
            && ty.is_none()
            && let Some(value) = self.test_meaning(mention)
        {
            return depth > 0 && self.moves(&value, None, true, depth - 1);
        }
        let moved = match ty {
            Some(ty) => self.shared.moved.associated(ty, &mention.name),
            None => names_item && self.shared.moved.item(&mention.name),
        };
        if moved || depth == 0 {
            return moved;
        }
        if mention.called {
            let key = (
                self.test.file.clone(),
                self.owner.file.clone(),
                self.owner.name.clone(),
                mention.clone(),
                depth,
            );
            if let Ok(known) = self.shared.calls.lock()
                && let Some(answer) = known.get(&key)
            {
                return *answer;
            }
            let functions = self.index.functions();
            let named = self.shared.named.get_or_init(|| {
                let mut named = BTreeMap::<String, Vec<usize>>::new();
                for (at, function) in functions.iter().enumerate() {
                    named.entry(function.name.clone()).or_default().push(at);
                }
                named
            });
            let mut bodies = (named.get(&mention.name).into_iter().flatten())
                .filter_map(|at| functions.get(*at))
                .filter(|function| container_is(function, ty));
            let followed: Vec<&FunctionSummary> = bodies.by_ref().take(CANDIDATES).collect();
            let answer = bodies.next().is_none()
                && followed.iter().any(|function| {
                    self.moves(&function.body, self_type(function), false, depth - 1)
                });
            if let Ok(mut known) = self.shared.calls.lock() {
                known.insert(key, answer);
            }
            return answer;
        }
        if !names_item {
            return false;
        }
        let in_scope = constant_scope(self.index, self.test, &self.owner.file);
        single_constant_value(self.index, &mention.name, &in_scope)
            .is_some_and(|value| self.moves(&value, ty, false, depth - 1))
    }

    /// The text a bare name stands for in the test: its `let`, or the path of
    /// a `use path as name;` in the test's file.
    fn test_meaning(&self, mention: &Mention) -> Option<String> {
        if mention.qualifier.is_some() {
            return None;
        }
        let facts = self.index.files().get(&self.test.file)?;
        let source = &facts.data().source;
        // Only a file of its own hides an item from the whole test file; an
        // inline test shares its file with the production item.
        let own_file = crate::analysis::rust_index::is_test_file(&self.test.file);
        if mention.called {
            let own = facts.functions.iter().find(|function| {
                own_file && function.name == mention.name && container_is(function, None)
            });
            if let Some(function) = own {
                return Some(function.body.to_string());
            }
        } else if receiver_let_bindings(self.test, &mention.name)
            .is_none_or(|bindings| !bindings.is_empty())
        {
            // A binding that cannot be read keeps today's reading.
            return Some(
                expected_operand_value(self.index, self.test, &mention.name, self.owner)
                    .unwrap_or_default(),
            );
        } else if let Some(value) =
            declared_constant(&self.test.body, &mention.name).or_else(|| {
                own_file
                    .then(|| {
                        self.shared
                            .file_constants
                            .get(&self.test.file, source, &mention.name)
                    })
                    .flatten()
            })
        {
            return Some(value);
        }
        let renames = self.shared.renames_in(&self.test.file, source);
        let call = if mention.called { "()" } else { "" };
        renames
            .get(&mention.name)
            .map(|path| format!("{path}{call}"))
    }
}

mod file_constants;

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn follows_constant_keyword(before: &str) -> bool {
    before.ends_with(char::is_whitespace)
        && matches!(
            before.trim_end().rsplit(|c| !is_word(c)).next(),
            Some("const" | "static")
        )
}

fn initializer(rest: &str) -> Option<String> {
    let (_, value) = rest.split_once('=')?;
    Some(value.split(';').next()?.trim().to_string())
}

/// The initializer of the `const` or `static` `name` that `text` declares.
fn declared_constant(text: &str, name: &str) -> Option<String> {
    if !text.contains(name) {
        return None;
    }
    let masked = mask_comments_and_strings(text);
    masked.match_indices(name).find_map(|(at, _)| {
        let before = masked.get(..at)?;
        let rest = masked.get(at + name.len()..)?.trim_start();
        if !rest.starts_with(':') || !follows_constant_keyword(before) {
            return None;
        }
        initializer(rest)
    })
}

/// Every `path as name` of the `use` statements in `source`, by name. A
/// nested tree gives the path inside its braces.
fn use_renames(source: &str) -> BTreeMap<String, String> {
    let masked = mask_comments_and_strings(source);
    masked
        .split(';')
        .filter_map(|statement| {
            let at = statement.find("use ")?;
            statement.get(at + "use ".len()..)
        })
        .flat_map(|tree| tree.split(['{', '}', ',']))
        .filter_map(|leaf| {
            let (path, name) = leaf.split_once(" as ")?;
            Some((name.trim().to_string(), path.trim().to_string()))
        })
        .collect()
}

fn is_type(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_uppercase())
}

fn container_is(function: &FunctionSummary, ty: Option<&str>) -> bool {
    match (ty, self_type(function)) {
        (Some(ty), Some(own)) => own == ty,
        (None, None) => matches!(function.item.container, FunctionContainer::Free),
        _ => false,
    }
}

/// The type of the `impl` holding `function`, without its path or generics.
fn self_type(function: &FunctionSummary) -> Option<&str> {
    match &function.item.container {
        FunctionContainer::Inherent { self_ty } | FunctionContainer::TraitImpl { self_ty, .. } => {
            let path = self_ty.split('<').next()?.trim();
            path.rsplit("::").next()
        }
        _ => None,
    }
}

/// The names `text` mentions, comments and strings masked. A method, a field
/// and a path's own qualifiers are left out.
fn mentions(text: &str) -> BTreeSet<Mention> {
    let masked = mask_comments_and_strings(text);
    let mut found = BTreeSet::new();
    let mut rest = 0;
    while let Some(start) = masked[rest..].find(is_word).map(|at| rest + at) {
        let end = masked[start..]
            .find(|c: char| !is_word(c))
            .map_or(masked.len(), |at| start + at);
        rest = end;
        let name = &masked[start..end];
        let before = masked[..start].trim_end();
        let after = masked[end..].trim_start();
        let member = before.ends_with('.') && !before.ends_with("..");
        if member || after.starts_with("::") && !after.starts_with("::<") {
            continue;
        }
        if name.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let qualifier = before.strip_suffix("::").map(|path| {
            let path = path.trim_end();
            path[path.rfind(|c: char| !is_word(c)).map_or(0, |at| {
                at + path[at..].chars().next().map_or(1, char::len_utf8)
            })..]
                .to_string()
        });
        found.insert(Mention {
            qualifier,
            name: name.to_string(),
            called: after.starts_with('(') || after.starts_with("::<"),
            is_macro: after.starts_with('!') && !after.starts_with("!="),
        });
    }
    found
}

#[cfg(test)]
mod tests;
