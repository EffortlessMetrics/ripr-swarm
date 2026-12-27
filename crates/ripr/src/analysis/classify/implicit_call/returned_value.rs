//! RIPR-SPEC-0240 / #22116: an iterator or `Drop` value a test gets from a
//! function and uses without naming its type.
//!
//! `start.iter_days().rev()` calls `next_back` on the `Days` that `iter_days`
//! is declared to return, yet `Days` never appears in the test. This reader
//! follows the declared return type to the value, the value through the test's
//! own `let` and the standard lazy adapters, and lists how it is used. The
//! caller withholds a gap on the answer and credits nothing.
//!
//! It answers no unless all of these are read from syntax:
//!
//! - the call runs a workspace function declared to return the impl's type:
//!   an inherent method on a receiver of its type, a method of a trait that
//!   extends `Iterator`, or a free function no import takes from another crate;
//! - the value is used in a way that may call the changed method: a draw from
//!   the back (`.rev().collect()`) for `next_back`, `.size_hint()` for
//!   `size_hint`. For `drop`, every use must be one this file reads, and none
//!   may keep the value alive;
//! - nothing [`may_execute`] knows of keeps the call or the use from running,
//!   such as a branch, a closure, a `cfg` or an earlier `return`;
//! - an exact assertion stands in the same statement or below, and for `drop`
//!   below the end of the value's scope. Whether it depends on the value is
//!   what stays unknown.

use super::super::indirect_owner::asserting_tests_spelling;
use crate::analysis::facts::cfg_predicates;
use crate::analysis::facts::{
    FunctionContainer, FunctionSourceRole, TestFact, test_gate_is_default_enabled,
};
use crate::analysis::rust_index::{FunctionSummary, RustIndex};
use crate::domain::OracleStrength;
use ra_ap_syntax::{
    AstNode, Edition, SourceFile, SyntaxNode, ast,
    ast::{HasArgList, HasGenericArgs, HasLoopBody, HasName},
};
use std::collections::BTreeSet;

/// Standard iterator methods that wrap the iterator and draw from it as they
/// are drawn from, so a use of the result is a use of the value.
const LAZY_ADAPTERS: &[&str] = &[
    "by_ref",
    "chain",
    "cloned",
    "copied",
    "enumerate",
    "filter",
    "filter_map",
    "flat_map",
    "flatten",
    "fuse",
    "inspect",
    "into_iter",
    "map",
    "map_while",
    "peekable",
    "rev",
    "scan",
    "skip",
    "skip_while",
    "step_by",
    "take",
    "take_while",
    "zip",
];

/// Methods that draw until the iterator ends, so that both halves of a
/// `chain` run.
const EXHAUSTS: &[&str] = &[
    "collect",
    "count",
    "extend",
    "fold",
    "for",
    "for_each",
    "last",
    "max",
    "max_by",
    "max_by_key",
    "min",
    "min_by",
    "min_by_key",
    "partition",
    "product",
    "reduce",
    "rfold",
    "sum",
    "unzip",
];

/// Methods the standard collections, strings and paths have themselves. A trait that extends
/// `Iterator` may declare the same name, and the receiver is not typed.
const COLLECTION_METHODS: &[&str] = &[
    "ancestors",
    "array_chunks",
    "array_windows",
    "as_chunks",
    "bytes",
    "char_indices",
    "chars",
    "chunk_by",
    "chunk_by_mut",
    "chunks",
    "chunks_exact",
    "chunks_exact_mut",
    "chunks_mut",
    "concat",
    "components",
    "dedup",
    "dedup_by",
    "dedup_by_key",
    "difference",
    "drain",
    "encode_utf16",
    "escape_ascii",
    "escape_debug",
    "escape_default",
    "escape_unicode",
    "extract_if",
    "incoming",
    "intersection",
    "into_keys",
    "into_values",
    "iter",
    "iter_mut",
    "keys",
    "lines",
    "match_indices",
    "matches",
    "range",
    "range_mut",
    "repeat",
    "rchunks",
    "rchunks_exact",
    "rchunks_exact_mut",
    "rchunks_mut",
    "rmatch_indices",
    "rmatches",
    "rsplit",
    "rsplit_mut",
    "rsplit_terminator",
    "rsplitn",
    "rsplitn_mut",
    "splice",
    "split",
    "split_ascii_whitespace",
    "split_inclusive",
    "split_mut",
    "split_terminator",
    "split_whitespace",
    "splitn",
    "splitn_mut",
    "symmetric_difference",
    "to_lowercase",
    "to_vec",
    "to_uppercase",
    "union",
    "utf8_chunks",
    "values",
    "values_mut",
    "windows",
];

/// Methods that run the iterator from its front.
const DRAWS: &[&str] = &[
    "all",
    "any",
    "cmp",
    "collect",
    "count",
    "eq",
    "find",
    "find_map",
    "fold",
    "for_each",
    "is_sorted",
    "last",
    "max",
    "max_by",
    "max_by_key",
    "min",
    "min_by",
    "min_by_key",
    "ne",
    "next",
    "nth",
    "partition",
    "peek",
    "position",
    "product",
    "reduce",
    "sum",
    "try_fold",
    "try_for_each",
    "unzip",
];

/// Methods that run the iterator from its back.
const DRAWS_BACK: &[&str] = &[
    "next_back",
    "nth_back",
    "rfind",
    "rfold",
    "rposition",
    "try_rfold",
];

/// Methods whose default runs `fold` and never `next`.
const FOLDS: &[&str] = &[
    "count",
    "fold",
    "for_each",
    "last",
    "max",
    "max_by",
    "max_by_key",
    "min",
    "min_by",
    "min_by_key",
    "product",
    "reduce",
    "sum",
];

/// Methods of another iterator or collection that draw from an argument.
const DRAWS_ARGUMENT: &[&str] = &[
    "cmp",
    "eq",
    "extend",
    "ge",
    "gt",
    "le",
    "lt",
    "ne",
    "partial_cmp",
];

/// Ways a value escapes its destructor.
const KEEPS_ALIVE: &[&str] = &["ManuallyDrop", "MaybeUninit", "forget", "into_raw", "leak"];

/// Standard macros that evaluate what stands between their parentheses (an
/// assertion its message only when it is broken). Another macro may drop its
/// arguments.
const EVALUATES: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_matches",
    "assert_ne",
    "dbg",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_matches",
    "debug_assert_ne",
    "eprintln",
    "format",
    "print",
    "println",
    "write",
    "writeln",
];

/// Adapters that ask for one item at a time under `fold`, so the `fold` of the
/// iterator inside does not run.
const DRAWS_SINGLY: &[&str] = &[
    "by_ref",
    "map_while",
    "scan",
    "skip_while",
    "step_by",
    "take",
    "take_while",
    "zip",
];

/// Adapters that may end before the iterator inside does.
const ENDS_EARLY: &[&str] = &["map_while", "scan", "take", "take_while", "zip"];

/// Methods that build something and may do so through `fold`: `collect` into a
/// `String` or a set does.
const MAY_FOLD: &[&str] = &["collect", "extend", "partition", "unzip"];

/// Folds that ask for their first item on its own.
const ASKS_THEN_FOLDS: &[&str] = &[
    "max",
    "max_by",
    "max_by_key",
    "min",
    "min_by",
    "min_by_key",
    "reduce",
];

/// Adapters that pass `nth` and `nth_back` on as they are.
const PASSES_JUMPS: &[&str] = &["by_ref", "copied", "enumerate", "fuse", "into_iter", "rev"];

/// How deep a `let` of a `let`, or a helper of a helper, is followed.
const MAX_STEPS: usize = 4;

/// How a test uses a value.
#[derive(Default)]
struct Uses {
    /// Methods called on the value itself.
    direct: BTreeSet<String>,
    /// Draws from the front of the value, by the method that runs on it.
    front: BTreeSet<String>,
    /// Draws from its back: `rev().next()` is `next_back` here.
    back: BTreeSet<String>,
    /// A draw passed an adapter that calls `nth`, from the front and from the
    /// back.
    jumps: [bool; 2],
    /// It was given to a function or put into another value.
    moved: bool,
    /// It stands somewhere this reader does not follow.
    unread: bool,
    /// Its length was asked for, through any adapters.
    lengths: BTreeSet<String>,
}

/// The adapters between the value and the expression being followed. A pair
/// holds one answer for the front of the value and one for its back.
#[derive(Clone, Copy, Default)]
struct Path {
    adapted: bool,
    reversed: bool,
    /// The first item is asked for with `nth` or `nth_back`.
    jumps: [bool; 2],
    /// So is every item after it.
    jumps_always: [bool; 2],
    /// An adapter in between has no `nth` of its own, so a jump outside it asks
    /// the value for `next`.
    walks: [bool; 2],
    /// A fold outside asks for one item at a time.
    singly: [bool; 2],
    /// Another iterator of a `chain` is drawn first from this end, as seen
    /// from outside.
    front_waits: bool,
    back_waits: bool,
    /// An adapter outside a `chain` may end before its far end is reached.
    cut: bool,
}

impl Path {
    /// Notes that an adapter asks the iterator inside for `nth` at `end`, only
    /// for its first item or `always`.
    fn jump(&mut self, end: usize, always: bool) {
        if !self.walks[end] {
            self.jumps[end] = true;
            self.jumps_always[end] |= always;
        }
    }
}

impl Uses {
    fn draw(&mut self, method: &str, path: Path) {
        let back = DRAWS_BACK.contains(&method);
        let waits = if back {
            path.back_waits
        } else {
            path.front_waits
        };
        if waits && (path.cut || !EXHAUSTS.contains(&method)) {
            return;
        }
        let end = usize::from(back != path.reversed);
        self.jumps[end] |= path.jumps[end];
        // A `max` asks for one item before it folds the others.
        let folds = method == "rfold"
            || (FOLDS.contains(&method)
                && !(path.jumps_always[end] && ASKS_THEN_FOLDS.contains(&method)));
        // `skip(1).next()` asks the value for `nth` and nothing else. Drawn to
        // the end it goes on with `next`, and so does a fold through `take`.
        let single = if back { "next_back" } else { "next" };
        let method =
            if path.jumps[end] && !folds && (path.jumps_always[end] || !EXHAUSTS.contains(&method))
            {
                if back { "nth_back" } else { "nth" }
            } else if path.singly[end] && folds {
                single
            } else {
                method
            };
        let method = if path.reversed {
            reversed_method(method)
        } else {
            method
        };
        let drawn = if end == 1 {
            &mut self.back
        } else {
            &mut self.front
        };
        drawn.insert(method.to_string());
    }
}

/// What `Rev` runs on the iterator inside it for `method`.
fn reversed_method(method: &str) -> &str {
    match method {
        "next" => "next_back",
        "nth" => "nth_back",
        "find" => "rfind",
        "next_back" => "next",
        "nth_back" => "nth",
        "rfind" => "find",
        "rfold" => "fold",
        folds if FOLDS.contains(&folds) => "rfold",
        other => other,
    }
}

/// A trait method that a value some function returns may run.
pub(super) struct ReturnedValue<'a> {
    owner: &'a FunctionSummary,
    index: &'a RustIndex,
    /// Functions declared to return the impl's type, or an `Option` or
    /// `Result` of it.
    producers: Vec<Producer<'a>>,
    /// Methods the impl's type defines itself.
    own_methods: BTreeSet<&'a str>,
}

struct Producer<'a> {
    function: &'a FunctionSummary,
    wrapped: bool,
}

impl<'a> ReturnedValue<'a> {
    /// `None` for another trait, when no workspace function returns `self_type`,
    /// or when the name, the impl or the build leaves open which code runs.
    pub(super) fn of(
        owner: &'a FunctionSummary,
        self_type: &'a str,
        trait_name: &str,
        index: &'a RustIndex,
    ) -> Option<Self> {
        if !matches!(
            trait_name,
            "Iterator" | "DoubleEndedIterator" | "ExactSizeIterator" | "Drop"
        ) {
            return None;
        }
        let producers: Vec<Producer<'a>> = index
            .functions()
            .iter()
            .filter(|function| function.source_role == FunctionSourceRole::Production)
            .filter_map(|function| {
                if !may_return(function, self_type) {
                    return None;
                }
                let wrapped = !returns(function, self_type, 0);
                if wrapped && !returns(function, self_type, 1) {
                    return None;
                }
                (!name_is_foreign(self_type, &function.file, index)
                    && !return_path_is_foreign(function, index))
                .then_some(Producer { function, wrapped })
            })
            .collect();
        // Whether the test run builds the impl, or all of its body, is not known.
        if owner.body.contains("#[cfg(") {
            return None;
        }
        if owner
            .attrs
            .iter()
            .chain(&owner.impl_attrs)
            .any(|attribute| selects_a_build(attribute))
        {
            return None;
        }
        // `impl Iterator for Cursor<Fwd>` beside `impl .. for Cursor<Bwd>`: which
        // one the value runs depends on its type arguments.
        let implemented = index
            .functions()
            .iter()
            .filter(|function| {
                function.name == owner.name && container_type(function) == Some(self_type)
            })
            .count();
        if producers.is_empty() || implemented > 1 || !type_is_declared_once(self_type, index) {
            return None;
        }
        let own_methods = index
            .functions()
            .iter()
            .filter(|function| container_type(function) == Some(self_type))
            .map(|function| function.name.as_str())
            .collect();
        Some(Self {
            owner,
            index,
            producers,
            own_methods,
        })
    }

    /// The positions in `index.tests()` of up to `limit` tests that get such a
    /// value, use it so that the owner may run, and make an exact assertion
    /// after that.
    pub(super) fn tests(&self, limit: usize) -> Vec<usize> {
        let names: BTreeSet<&str> = self
            .producers
            .iter()
            .map(|producer| producer.function.name.as_str())
            .collect();
        let spelling: BTreeSet<usize> = names
            .into_iter()
            .flat_map(|name| asserting_tests_spelling(name, self.index).to_vec())
            .collect();
        spelling
            .into_iter()
            .filter(|position| {
                self.index
                    .tests()
                    .get(*position)
                    .is_some_and(|test| self.used_by(test))
            })
            .take(limit)
            .collect()
    }

    fn used_by(&self, test: &TestFact) -> bool {
        let body: &str = test.body.as_ref();
        if test
            .attrs
            .iter()
            .any(|attribute| selects_a_build(attribute) || may_not_finish(attribute))
            || file_selects_a_build(&test.file, self.index)
            || !test
                .assertions
                .iter()
                .any(|assertion| assertion.strength == OracleStrength::Strong)
            || (self.owner.name == "drop" && mentions_any(body, KEEPS_ALIVE))
        {
            return false;
        }
        let parsed = SourceFile::parse(&macros_as_calls(body), Edition::CURRENT).tree();
        let reader = Reader {
            root: parsed.syntax(),
            file: &test.file,
            index: self.index,
        };
        parsed
            .syntax()
            .descendants()
            .filter_map(ast::Expr::cast)
            .any(|call| {
                self.is_made_by(&reader, &call)
                    && may_execute(call.syntax())
                    && exact_assertion_from(test, &call, self.owner.name == "drop")
                    && self.may_run(&reader, &call)
            })
            && !module_selects_a_build(test, self.index)
    }

    /// Whether `expr` is a call that returns the impl's type: a producer, or
    /// the unwrapped result of one that returns an `Option` or `Result`.
    fn is_made_by(&self, reader: &Reader<'_>, expr: &ast::Expr) -> bool {
        let unwrapped = match expr {
            ast::Expr::TryExpr(inner) => inner.expr(),
            ast::Expr::MethodCallExpr(call)
                if call
                    .name_ref()
                    .is_some_and(|name| matches!(name.text(), "unwrap" | "expect")) =>
            {
                call.receiver()
            }
            _ => None,
        };
        match unwrapped {
            Some(inner) => self.calls_producer(reader, &inner, true),
            None => self.calls_producer(reader, expr, false),
        }
    }

    fn calls_producer(&self, reader: &Reader<'_>, call: &ast::Expr, wrapped: bool) -> bool {
        let is_producer = |function: &FunctionSummary| {
            self.producers
                .iter()
                .any(|producer| producer.wrapped == wrapped && producer.function.id == function.id)
        };
        match call {
            ast::Expr::MethodCallExpr(method) => {
                let (Some(name), Some(receiver)) = (method.name_ref(), method.receiver()) else {
                    return false;
                };
                let name = name.text().to_string();
                self.producers.iter().any(|producer| {
                    producer.wrapped == wrapped
                        && producer.function.name == name
                        && match &producer.function.item.container {
                            FunctionContainer::Inherent { self_ty }
                            | FunctionContainer::TraitImpl { self_ty, .. } => {
                                let receiver_type = outer_name(self_ty);
                                reader.is_of_type(&receiver, receiver_type, 0, 0)
                                    && self.every_method(receiver_type, &name, &is_producer)
                                    && type_is_declared_once(receiver_type, self.index)
                            }
                            // Every iterator has the methods of a trait that
                            // extends `Iterator`; another trait's receiver
                            // would have to be typed.
                            FunctionContainer::Trait { trait_name } => {
                                !COLLECTION_METHODS.contains(&name.as_str())
                                    && extends_iterator(trait_name, producer.function, self.index)
                                    && reader.mentions(trait_name)
                                    && self
                                        .index
                                        .functions()
                                        .iter()
                                        .filter(|function| {
                                            function.name == name && function.item.has_self_param
                                        })
                                        .all(is_producer)
                            }
                            _ => false,
                        }
                })
            }
            ast::Expr::CallExpr(plain) => {
                let Some((holder, called)) = called_path(plain) else {
                    return false;
                };
                if !self
                    .producers
                    .iter()
                    .any(|producer| producer.function.name == called)
                {
                    return false;
                }
                // `Clock::every_tick()`.
                if let Some(holder) = holder.filter(|name| name.starts_with(char::is_uppercase)) {
                    return !reader.is_foreign(callee(plain), &holder)
                        && self.every_method(&holder, &called, &is_producer)
                        && type_is_declared_once(&holder, self.index);
                }
                let Some(name) = reader
                    .workspace_function(plain)
                    .filter(|name| !is_an_alias(name, self.index))
                else {
                    return false;
                };
                let mut candidates = self
                    .index
                    .functions()
                    .iter()
                    .filter(|function| {
                        function.name == name
                            && matches!(
                                function.item.container,
                                FunctionContainer::Free
                                    | FunctionContainer::Local
                                    | FunctionContainer::Unknown
                            )
                    })
                    .peekable();
                candidates.peek().is_some() && candidates.all(is_producer)
            }
            _ => false,
        }
    }

    /// Whether the workspace declares `holder::name`, and only as producers: an
    /// inherent method, another trait or another `impl Store<Raw>` may share it.
    fn every_method(
        &self,
        holder: &str,
        name: &str,
        is_producer: &dyn Fn(&FunctionSummary) -> bool,
    ) -> bool {
        let mut methods = self
            .index
            .functions()
            .iter()
            .filter(|function| function.name == name && container_type(function) == Some(holder))
            .peekable();
        methods.peek().is_some() && methods.all(is_producer)
    }

    /// Whether the uses of `value` may call the owner.
    fn may_run(&self, reader: &Reader<'_>, value: &ast::Expr) -> bool {
        let mut uses = Uses::default();
        reader.collect_uses(value, Path::default(), &mut uses, 0);
        let method = self.owner.name.as_str();
        // The type's own method stands for the trait's default of the name. An
        // adapter may pass `count` on to it, so it counts through those too.
        let own = |name: &str| name != method && self.own_methods.contains(name);
        // The type's own `rev`, `take` and so on may return anything.
        if method != "drop"
            && uses
                .direct
                .iter()
                .any(|name| LAZY_ADAPTERS.contains(&name.as_str()) && own(name))
        {
            return false;
        }
        // An overridden `fold` runs instead of `next` under `sum` and the like,
        // and an overridden `rfold` instead of `next_back`.
        let draws = |drawn: &BTreeSet<String>, fold: &str| {
            drawn.iter().any(|name| {
                let name = name.as_str();
                !own(name) && !(own(fold) && (FOLDS.contains(&name) || MAY_FOLD.contains(&name)))
            })
        };
        let folds = |drawn: &BTreeSet<String>| {
            drawn
                .iter()
                .any(|name| FOLDS.contains(&name.as_str()) && !own(name))
        };
        match method {
            // A workspace method that takes `self` may keep it from dropping.
            "drop" => {
                !uses.moved
                    && !uses.unread
                    && !uses.direct.contains("into")
                    && !uses.direct.contains("try_into")
                    && !self.index.functions().iter().any(|function| {
                        uses.direct.contains(&function.name) && takes_self_by_value(function)
                    })
            }
            "next" => uses.direct.contains(method) || draws(&uses.front, "fold"),
            "next_back" => uses.direct.contains(method) || draws(&uses.back, "rfold"),
            "fold" => folds(&uses.front),
            "rfold" => uses.back.contains(method),
            "nth" => uses.direct.contains(method) || uses.jumps[0],
            "nth_back" => uses.direct.contains(method) || uses.jumps[1],
            "size_hint" => {
                uses.lengths.contains(method)
                    || (uses.lengths.contains("len") && !self.own_methods.contains("len"))
            }
            // Not every adapter passes `len` on.
            "len" => uses.direct.contains(method),
            other => uses.direct.contains(other),
        }
    }
}

/// One function's text, read for what its values are and where they go.
struct Reader<'a> {
    root: &'a SyntaxNode,
    file: &'a std::path::Path,
    index: &'a RustIndex,
}

impl Reader<'_> {
    /// The workspace function a call by path may run, by name. A path into
    /// another crate, an associated function, a local and a name the file
    /// imports from another crate are not one.
    fn workspace_function(&self, call: &ast::CallExpr) -> Option<String> {
        let (holder, name) = called_path(call)?;
        let foreign = match &holder {
            Some(holder) => {
                holder.starts_with(char::is_uppercase)
                    || crate_is_foreign(&first_segment(callee(call)?)?, self.file, self.index)
                    || name_is_foreign(holder, self.file, self.index)
            }
            None => self.binds(&name) || name_is_foreign(&name, self.file, self.index),
        };
        (!foreign).then_some(name)
    }

    /// Whether this text or its file names the trait or imports everything
    /// from somewhere.
    fn mentions(&self, trait_name: &str) -> bool {
        let names = |text: &str| mentions_any(text, &[trait_name]) || text.contains("::*");
        names(&self.root.text().to_string())
            || self
                .index
                .files()
                .get(self.file)
                .is_some_and(|file| names(file.data().source.as_ref()))
    }

    /// Whether `expr` holds a `wanted` inside `wrappers` layers of `Option` or
    /// `Result`: a literal or constructor of it, a call of an associated
    /// function declared to return it, or a local bound once to such a value.
    fn is_of_type(&self, expr: &ast::Expr, wanted: &str, wrappers: usize, steps: usize) -> bool {
        if steps > MAX_STEPS {
            return false;
        }
        match expr {
            ast::Expr::ParenExpr(inner) => inner
                .expr()
                .is_some_and(|inner| self.is_of_type(&inner, wanted, wrappers, steps)),
            ast::Expr::RefExpr(inner) => inner
                .expr()
                .is_some_and(|inner| self.is_of_type(&inner, wanted, wrappers, steps)),
            ast::Expr::TryExpr(inner) => inner
                .expr()
                .is_some_and(|inner| self.is_of_type(&inner, wanted, wrappers + 1, steps)),
            ast::Expr::MethodCallExpr(call) => {
                let Some(name) = call.name_ref() else {
                    return false;
                };
                matches!(name.text(), "unwrap" | "expect")
                    && call
                        .receiver()
                        .is_some_and(|inner| self.is_of_type(&inner, wanted, wrappers + 1, steps))
            }
            ast::Expr::RecordExpr(record) => {
                wrappers == 0
                    && record
                        .path()
                        .and_then(|path| path.segment())
                        .and_then(|segment| segment.name_ref())
                        .is_some_and(|name| name.text() == wanted)
                    && !self.is_foreign(record.path(), wanted)
            }
            ast::Expr::CallExpr(call) => {
                let Some((holder, name)) = called_path(call) else {
                    return false;
                };
                if self.is_foreign(callee(call), wanted) {
                    return false;
                }
                if holder.as_deref() == Some(wanted) {
                    let mut candidates = self
                        .index
                        .functions()
                        .iter()
                        .filter(|function| {
                            function.name == name && container_type(function) == Some(wanted)
                        })
                        .peekable();
                    return candidates.peek().is_some()
                        && candidates.all(|function| returns(function, wanted, wrappers));
                }
                holder.is_none() && name == wanted && wrappers == 0
            }
            ast::Expr::PathExpr(path) => {
                let name = path.syntax().text().to_string();
                let Some(binding) = self.only_binding(&name) else {
                    // A unit struct is its own value.
                    return wrappers == 0 && name == wanted && !self.binds(&name);
                };
                if let Some(annotated) = binding.ty() {
                    return wrappers == 0
                        && last_segment(&annotated)
                            .and_then(|segment| segment.name_ref())
                            .is_some_and(|name| name.text() == wanted)
                        && !type_root(&annotated)
                            .is_some_and(|root| crate_is_foreign(&root, self.file, self.index))
                        && !name_is_foreign(wanted, self.file, self.index);
                }
                binding
                    .initializer()
                    .is_some_and(|value| self.is_of_type(&value, wanted, wrappers, steps + 1))
            }
            _ => false,
        }
    }

    /// Adds every use of `value`, which stands behind the adapters of `path`,
    /// to `uses`.
    fn collect_uses(&self, value: &ast::Expr, mut path: Path, uses: &mut Uses, steps: usize) {
        if steps > MAX_STEPS || !may_execute(value.syntax()) {
            uses.unread = true;
            return;
        }
        let mut node = value.syntax().clone();
        while let Some(parent) = node.parent() {
            if ast::ParenExpr::can_cast(parent.kind()) || ast::RefExpr::can_cast(parent.kind()) {
                node = parent;
                continue;
            }
            if let Some(call) = ast::MethodCallExpr::cast(parent.clone()) {
                let Some(name) = call.name_ref().map(|name| name.text().to_string()) else {
                    uses.unread = true;
                    return;
                };
                if !path.adapted {
                    uses.direct.insert(name.clone());
                }
                if LAZY_ADAPTERS.contains(&name.as_str()) {
                    let zero = first_argument_is_zero(&call);
                    if zero && name == "take" {
                        return;
                    }
                    path.adapted |= name != "into_iter" && name != "by_ref";
                    path.cut |= (path.front_waits || path.back_waits)
                        && ENDS_EARLY.contains(&name.as_str());
                    if name == "rev" {
                        path.reversed = !path.reversed;
                        std::mem::swap(&mut path.front_waits, &mut path.back_waits);
                    }
                    // Counted from the value: `rev().skip(1)` jumps from its back.
                    let near = usize::from(path.reversed);
                    let far = 1 - near;
                    match name.as_str() {
                        // It drops the items over its limit with one
                        // `nth_back`, and a fold from its back then runs the
                        // `rfold` of the iterator inside.
                        "take" => {
                            path.jump(far, true);
                            path.singly[near] = true;
                        }
                        // Its first item is `nth(0)`.
                        "step_by" => {
                            path.jump(near, true);
                            path.jump(far, true);
                            path.singly = [true; 2];
                        }
                        "skip" => {
                            if !zero {
                                path.jump(near, false);
                            }
                            path.singly[far] = true;
                        }
                        "peekable" => path.walks[far] = true,
                        other => {
                            if DRAWS_SINGLY.contains(&other) {
                                path.singly = [true; 2];
                            }
                            if !PASSES_JUMPS.contains(&other) {
                                path.walks = [true; 2];
                            }
                        }
                    }
                    path.back_waits |= name == "chain";
                    node = parent;
                    continue;
                }
                if DRAWS.contains(&name.as_str()) || DRAWS_BACK.contains(&name.as_str()) {
                    uses.draw(&name, path);
                } else if name == "len" || name == "size_hint" {
                    uses.lengths.insert(name);
                }
                return;
            }
            if let Some(arguments) = ast::ArgList::cast(parent.clone()) {
                let at = arguments
                    .args()
                    .position(|argument| argument.syntax() == &node);
                match parent.parent().and_then(ast::Expr::cast) {
                    Some(ast::Expr::CallExpr(call)) => {
                        let called = called_path(&call);
                        uses.moved |= called.as_ref().is_none_or(|(_, name)| name != "drop");
                        if called.is_some_and(|(holder, name)| {
                            holder.is_some_and(|holder| holder.starts_with(char::is_uppercase))
                                && name == "from_iter"
                        }) {
                            path.adapted = true;
                            uses.draw("collect", path);
                        } else if let Some(at) = at {
                            self.collect_helper_uses(&call, at, path, uses, steps);
                        }
                    }
                    Some(ast::Expr::MethodCallExpr(call)) => {
                        let Some(name) = call.name_ref().map(|name| name.text().to_string()) else {
                            return;
                        };
                        uses.moved = true;
                        if name == "chain" {
                            path.adapted = true;
                            path.front_waits = true;
                            node = call.syntax().clone();
                            continue;
                        }
                        if DRAWS_ARGUMENT.contains(&name.as_str())
                            && !self
                                .index
                                .functions()
                                .iter()
                                .any(|function| function.name == name)
                        {
                            path.adapted = true;
                            uses.draw(if name == "extend" { "extend" } else { "next" }, path);
                        }
                    }
                    _ => {}
                }
                return;
            }
            if let Some(looped) = ast::ForExpr::cast(parent.clone()) {
                let in_body = looped.loop_body().is_some_and(|body| {
                    body.syntax().text_range().contains_range(node.text_range())
                });
                if !in_body {
                    path.adapted = true;
                    // A loop that may stop early draws one item for certain.
                    let stops = looped.loop_body().is_some_and(|body| {
                        body.syntax().descendants().any(|inside| {
                            ast::BreakExpr::can_cast(inside.kind())
                                || ast::ReturnExpr::can_cast(inside.kind())
                                || ast::TryExpr::can_cast(inside.kind())
                                || ast::ContinueExpr::cast(inside)
                                    .is_some_and(|next| next.lifetime().is_some())
                        })
                    });
                    uses.draw(if stops { "next" } else { "for" }, path);
                }
                return;
            }
            match ast::LetStmt::cast(parent.clone()).map(|binding| (binding.pat(), binding)) {
                Some((Some(ast::Pat::IdentPat(pattern)), binding)) => {
                    let after = usize::from(binding.syntax().text_range().end());
                    match pattern.name() {
                        Some(name) => {
                            self.collect_name_uses(name.text().as_ref(), after, path, uses, steps);
                        }
                        None => uses.unread = true,
                    }
                }
                // `let _ = pool.lock();` drops at once.
                Some((Some(ast::Pat::WildcardPat(_)), _)) => {}
                _ => {
                    uses.unread |= !ast::ExprStmt::can_cast(parent.kind())
                        && !ast::FieldExpr::can_cast(parent.kind());
                }
            }
            return;
        }
        uses.unread = true;
    }

    /// Adds the uses of the local `name` from byte `after` on. The name must
    /// be bound once in the text.
    fn collect_name_uses(
        &self,
        name: &str,
        after: usize,
        path: Path,
        uses: &mut Uses,
        steps: usize,
    ) {
        if self.bindings_of(name) != 1 || self.assigns(name) {
            uses.unread = true;
            return;
        }
        for used in self.root.descendants().filter_map(ast::PathExpr::cast) {
            if usize::from(used.syntax().text_range().start()) >= after
                && used.syntax().text() == name
            {
                self.collect_uses(&ast::Expr::PathExpr(used), path, uses, steps + 1);
            }
        }
    }

    /// Adds what the workspace function `call` runs does with its argument
    /// number `at`.
    fn collect_helper_uses(
        &self,
        call: &ast::CallExpr,
        at: usize,
        path: Path,
        uses: &mut Uses,
        steps: usize,
    ) {
        let Some(name) = self.workspace_function(call) else {
            return;
        };
        let mut named = self.index.functions().iter().filter(|function| {
            function.name == name && function.item.container == FunctionContainer::Free
        });
        let (Some(helper), None) = (named.next(), named.next()) else {
            return;
        };
        let parsed = SourceFile::parse(&macros_as_calls(&helper.body), Edition::CURRENT).tree();
        let Some(parameter) = parsed
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)
            .and_then(|item| item.param_list())
            .and_then(|list| list.params().nth(at))
            .and_then(|parameter| match parameter.pat()? {
                ast::Pat::IdentPat(pattern) => pattern.name(),
                _ => None,
            })
        else {
            return;
        };
        let reader = Reader {
            root: parsed.syntax(),
            file: &helper.file,
            index: self.index,
        };
        reader.collect_name_uses(parameter.text().as_ref(), 0, path, uses, steps + 1);
    }

    fn bindings_of(&self, name: &str) -> usize {
        self.root
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .filter(|pattern| pattern.name().is_some_and(|bound| bound.text() == name))
            .count()
    }

    /// The one `let` that binds `name`, when nothing else does.
    fn only_binding(&self, name: &str) -> Option<ast::LetStmt> {
        if self.bindings_of(name) != 1 {
            return None;
        }
        self.root
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .find(|pattern| pattern.name().is_some_and(|bound| bound.text() == name))
            .and_then(|pattern| ast::LetStmt::cast(pattern.syntax().parent()?))
    }

    /// Whether the text gives the local `name`, or a part of it, another value.
    fn assigns(&self, name: &str) -> bool {
        self.root
            .descendants()
            .filter_map(ast::BinExpr::cast)
            .filter(|both| matches!(both.op_kind(), Some(ast::BinaryOp::Assignment { .. })))
            .filter_map(|both| both.lhs())
            .any(|target| mentions_any(&target.syntax().text().to_string(), &[name]))
    }

    /// Whether `path` names an item of another crate, by its first segment or
    /// because the file imports `holder` from one.
    fn is_foreign(&self, path: Option<ast::Path>, holder: &str) -> bool {
        name_is_foreign(holder, self.file, self.index)
            || path.and_then(first_segment).is_some_and(|root| {
                crate_is_foreign(&root, self.file, self.index)
                    || name_is_foreign(&root, self.file, self.index)
            })
    }

    /// Whether the text binds `name` itself, as a local or a nested function.
    fn binds(&self, name: &str) -> bool {
        self.bindings_of(name) > 0
            || self
                .root
                .descendants()
                .filter_map(ast::Fn::cast)
                .filter_map(|item| item.name())
                .any(|bound| bound.text() == name)
    }
}

/// Whether the test runs the code at `node` whenever it runs at all, as far as
/// syntax shows: not quoted by `stringify!`, not under a `cfg`, and not behind
/// a branch, a closure, an `async` block, a function inside the test or an
/// earlier `return`, `break` or `continue`.
fn may_execute(node: &SyntaxNode) -> bool {
    let mut functions = 0;
    let mut inner = node.clone();
    let stands_open = node.ancestors().all(|around| {
        let from = std::mem::replace(&mut inner, around.clone()).text_range();
        let within = |part: Option<ast::Expr>| {
            part.is_some_and(|part| part.syntax().text_range().contains_range(from))
        };
        if around
            .children()
            .filter_map(ast::Attr::cast)
            .any(|attribute| mentions_any(&attribute.syntax().text().to_string(), &["cfg"]))
        {
            return false;
        }
        if ast::Fn::can_cast(around.kind()) {
            functions += 1;
            return functions == 1;
        }
        // `let Some(x) = y else { .. }`.
        if ast::LetElse::can_cast(around.kind()) {
            return false;
        }
        match ast::Expr::cast(around) {
            Some(ast::Expr::ForExpr(looped)) => {
                within(looped.iterable())
                    || looped.iterable().is_some_and(|all| holds_items(&all, 0))
            }
            Some(ast::Expr::BinExpr(both)) => {
                !matches!(both.op_kind(), Some(ast::BinaryOp::LogicOp(_))) || within(both.lhs())
            }
            // The message of an assertion is made only when it is broken.
            Some(ast::Expr::CallExpr(call)) => {
                // As `macros_as_calls` spells them.
                let called = called_path(&call).map(|(_, name)| name);
                let operands = match called.as_deref() {
                    Some("assert_" | "debug_assert_") => 1,
                    Some(
                        "assert_eq_"
                        | "assert_ne_"
                        | "assert_matches_"
                        | "debug_assert_eq_"
                        | "debug_assert_ne_"
                        | "debug_assert_matches_",
                    ) => 2,
                    _ => usize::MAX,
                };
                call.arg_list().is_none_or(|list| {
                    !list.args().skip(operands).any(|message| {
                        message
                            .syntax()
                            .text_range()
                            .contains_range(node.text_range())
                    })
                })
            }
            Some(ast::Expr::IfExpr(branch)) => within(branch.condition()),
            Some(ast::Expr::WhileExpr(looped)) => within(looped.condition()),
            Some(ast::Expr::MatchExpr(matched)) => within(matched.expr()),
            Some(ast::Expr::BlockExpr(block)) => block.async_token().is_none(),
            Some(ast::Expr::ClosureExpr(closure)) => {
                let around = call_with_argument(closure.syntax());
                match around.as_ref().and_then(called_path) {
                    Some((_, name)) if name == "AssertUnwindSafe" => around
                        .and_then(|call| call_with_argument(call.syntax()))
                        .and_then(|call| called_path(&call))
                        .is_some_and(|(_, name)| name == "catch_unwind"),
                    called => called.is_some_and(|(_, name)| name == "catch_unwind"),
                }
            }
            _ => true,
        }
    });
    let start = node.text_range().start();
    stands_open
        && !node.ancestors().last().is_some_and(|root| {
            root.descendants()
                .take_while(|before| before.text_range().start() < start)
                .any(|before| {
                    (ast::ReturnExpr::can_cast(before.kind())
                        || ast::BreakExpr::can_cast(before.kind())
                        || ast::ContinueExpr::can_cast(before.kind()))
                        && !before
                            .ancestors()
                            .any(|around| ast::ClosureExpr::can_cast(around.kind()))
                })
        })
}

/// Whether `attribute` builds its item only for some feature or target. Only
/// a `cfg` that every ordinary test run meets does not.
fn selects_a_build(attribute: &str) -> bool {
    let text: String = attribute.split_whitespace().collect();
    text.contains("cfg(")
        && !["cfg(test)", "cfg(not(miri))", "cfg(any(test,"]
            .iter()
            .any(|met| text.contains(met))
}

/// Whether a test attribute may skip the test (`cfg_attr(windows, ignore)`) or
/// says that it panics, perhaps before it uses the value. Only Miri sets `miri`.
fn may_not_finish(attribute: &str) -> bool {
    let text: String = attribute.split_whitespace().collect();
    mentions_any(&text, &["should_panic"])
        || (text.contains("cfg_attr(")
            && !text.contains("cfg_attr(miri,")
            && mentions_any(&text, &["ignore"]))
}

/// Whether the file of a test holds an inner `#![cfg(feature = "slow")]`.
fn file_selects_a_build(file: &std::path::Path, index: &RustIndex) -> bool {
    let key = format!("returned value: {} is built for some", file.display());
    index.call_identity_memos.workspace_import_fact(&key, || {
        index.files().get(file).is_some_and(|facts| {
            let source: &str = facts.data().source.as_ref();
            source.contains("cfg")
                && SourceFile::parse(source, Edition::CURRENT)
                    .tree()
                    .syntax()
                    .children()
                    .filter_map(ast::Attr::cast)
                    .any(|attribute| selects_a_build(&attribute.syntax().text().to_string()))
        })
    })
}

/// Whether a module around the test in its file is built only for some feature
/// or target, unless the default features turn it on. It parses the file, so
/// it is asked last.
fn module_selects_a_build(test: &TestFact, index: &RustIndex) -> bool {
    let Some(facts) = index.files().get(&test.file) else {
        return false;
    };
    let source: &str = facts.data().source.as_ref();
    let defaults = index.member_crates.default_test_features(&test.file);
    let selects = |attribute: ast::Attr| {
        let text = attribute.syntax().text().to_string();
        selects_a_build(&text)
            && cfg_predicates::attribute_test_build_availability(&text) != Some(true)
            && !test_gate_is_default_enabled(&text, defaults.as_ref())
    };
    // Another module may hold a test of the same name.
    let line_of = |at: usize| {
        1 + source
            .get(..at)
            .map_or(0, |above| above.matches('\n').count())
    };
    SourceFile::parse(source, Edition::CURRENT)
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|item| {
            let range = item.syntax().text_range();
            item.name().is_some_and(|name| name.text() == test.name)
                && (line_of(range.start().into())..=line_of(range.end().into()))
                    .contains(&test.start_line)
        })
        .any(|item| {
            item.syntax()
                .ancestors()
                .filter_map(ast::Module::cast)
                .any(|module| {
                    let inner = module
                        .item_list()
                        .into_iter()
                        .flat_map(|list| list.syntax().children());
                    module
                        .syntax()
                        .children()
                        .chain(inner)
                        .filter_map(ast::Attr::cast)
                        .any(selects)
                })
        })
}

/// The call that `node` is an argument of.
fn call_with_argument(node: &SyntaxNode) -> Option<ast::CallExpr> {
    ast::CallExpr::cast(ast::ArgList::cast(node.parent()?)?.syntax().parent()?)
}

/// Whether a loop over `all` runs its body: a range, or a list written with
/// items here or in the one binding of the name. `steps` counts the names
/// followed: `let table = &table;` names an outer `table` and would find itself.
fn holds_items(all: &ast::Expr, steps: usize) -> bool {
    match all {
        ast::Expr::ParenExpr(inner) => inner.expr().is_some_and(|inner| holds_items(&inner, steps)),
        // `&mut vec![1]` may be emptied before the loop.
        ast::Expr::RefExpr(inner) => {
            inner.mut_token().is_none()
                && inner.expr().is_some_and(|inner| holds_items(&inner, steps))
        }
        ast::Expr::MethodCallExpr(call) => {
            call.name_ref().is_some_and(|name| {
                matches!(
                    name.text(),
                    "iter" | "into_iter" | "enumerate" | "copied" | "cloned" | "rev"
                )
            }) && call
                .receiver()
                .is_some_and(|receiver| holds_items(&receiver, steps))
        }
        ast::Expr::ArrayExpr(array) => {
            array.semicolon_token().is_none()
                && array.exprs().next().is_some()
                && !array
                    .syntax()
                    .descendants()
                    .any(|item| ast::Attr::can_cast(item.kind()))
        }
        ast::Expr::MacroExpr(made) => {
            let text: String = made
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter(|token| !token.kind().is_trivia())
                .map(|token| token.text().to_string())
                .collect();
            !text.contains("#[")
                && text.strip_prefix("vec!").is_some_and(|items| {
                    !items.contains(';') && items.chars().any(char::is_alphanumeric)
                })
        }
        // `0..=n` runs once at least when it starts at zero.
        ast::Expr::RangeExpr(range) => {
            let text = range.syntax().text().to_string();
            text.strip_prefix("0..=")
                .is_some_and(|to| !to.trim_start().starts_with('-'))
                || text.split_once("..").is_some_and(|(from, to)| {
                    match (
                        from.trim().parse::<u64>(),
                        to.trim().trim_start_matches('=').trim().parse::<u64>(),
                    ) {
                        (Ok(from), Ok(to)) => from < to,
                        _ => false,
                    }
                })
        }
        ast::Expr::PathExpr(path) => {
            let name = path.syntax().text();
            let Some(root) = path.syntax().ancestors().last() else {
                return false;
            };
            let mut values = root.descendants().filter_map(|item| {
                if let Some(binding) = ast::LetStmt::cast(item.clone()) {
                    let ast::Pat::IdentPat(pattern) = binding.pat()? else {
                        return None;
                    };
                    // A `mut` list may be emptied before the loop.
                    let settled = pattern.mut_token().is_none();
                    return (name == pattern.name()?.text())
                        .then(|| binding.initializer().filter(|_| settled));
                }
                let constant = ast::Const::cast(item)?;
                (name == constant.name()?.text()).then(|| constant.body())
            });
            matches!(
                (values.next(), values.next()),
                (Some(Some(value)), None) if !ast::PathExpr::can_cast(value.syntax().kind())
                    && steps < MAX_STEPS
                    && holds_items(&value, steps + 1)
            )
        }
        _ => false,
    }
}

/// Whether an exact assertion holds `call` or stands below its statement. A
/// destructor must have run by then, so for `drop` the assertion stands below
/// the end of the value's scope.
fn exact_assertion_from(test: &TestFact, call: &ast::Expr, drops: bool) -> bool {
    let statement = call
        .syntax()
        .ancestors()
        .find(|around| {
            around
                .parent()
                .is_some_and(|parent| ast::StmtList::can_cast(parent.kind()))
        })
        .unwrap_or_else(|| call.syntax().clone());
    let at = if drops {
        dropped_at(call, &statement)
    } else {
        usize::from(statement.text_range().start())
    };
    let above = test
        .body
        .get(..at)
        .map_or(0, |before| before.matches('\n').count());
    let line = test.start_line + above;
    test.assertions.iter().any(|assertion| {
        assertion.strength == OracleStrength::Strong
            && (assertion.line > line || (!drops && assertion.line == line))
    })
}

/// Where the value of `call`, made in `statement`, is dropped: at the end of
/// the statement, or for a `let` that keeps it at `drop(name)` or the end of
/// the block. A `drop(name)` under a branch does not get here: `collect_uses`
/// marks such a use as unread.
fn dropped_at(call: &ast::Expr, statement: &SyntaxNode) -> usize {
    let end = usize::from(statement.text_range().end());
    let Some(binding) = ast::LetStmt::cast(statement.clone()) else {
        return end;
    };
    // `let held = &pool.lock();` keeps the value to the end of the block, and
    // `drop(held)` ends the borrow only. `pool.lock().count` copies a field.
    let mut borrowed = false;
    let mut kept = binding.initializer();
    while let Some(value) = &kept {
        if value.syntax() == call.syntax() {
            break;
        }
        kept = match value {
            ast::Expr::RefExpr(outer) => {
                borrowed = true;
                outer.expr()
            }
            ast::Expr::ParenExpr(outer) => outer.expr(),
            ast::Expr::FieldExpr(outer) if borrowed => outer.expr(),
            ast::Expr::MethodCallExpr(outer)
                if outer
                    .name_ref()
                    .is_some_and(|name| LAZY_ADAPTERS.contains(&name.text())) =>
            {
                outer.receiver()
            }
            _ => None,
        };
    }
    let (Some(_), Some(block)) = (kept, statement.parent()) else {
        return end;
    };
    let block_end = usize::from(block.text_range().end());
    if borrowed {
        return block_end;
    }
    let Some(ast::Pat::IdentPat(pattern)) = binding.pat() else {
        return end;
    };
    let Some(name) = pattern.name() else {
        return end;
    };
    block
        .descendants()
        .filter_map(ast::CallExpr::cast)
        .find(|dropped| {
            called_path(dropped).is_some_and(|(_, called)| called == "drop")
                && dropped
                    .arg_list()
                    .and_then(|list| list.args().next())
                    .is_some_and(|value| value.syntax().text() == name.text())
        })
        .map_or(block_end, |dropped| {
            usize::from(dropped.syntax().text_range().end())
        })
}

/// Whether trait `name`, declared in the file of its method `function`, lists
/// `Iterator` as a supertrait.
fn extends_iterator(name: &str, function: &FunctionSummary, index: &RustIndex) -> bool {
    let Some(file) = index.files().get(&function.file) else {
        return false;
    };
    let code = crate::analysis::extract::mask_comments_and_strings(file.data().source.as_ref());
    code.match_indices("trait ").any(|(at, keyword)| {
        code.get(at + keyword.len()..)
            .and_then(|rest| rest.split('{').next())
            .and_then(|head| head.trim_start().strip_prefix(name))
            .and_then(|rest| rest.trim_start().strip_prefix(':'))
            .is_some_and(|bounds| mentions_any(bounds, &["Iterator"]))
    })
}

/// Whether the return type of `function` is written as a path into another
/// crate, or through a type parameter (`I::IntoIter`).
fn return_path_is_foreign(function: &FunctionSummary, index: &RustIndex) -> bool {
    let Some(ty) = declared_return(function) else {
        return true;
    };
    ty.syntax()
        .descendants()
        .filter_map(ast::PathType::cast)
        .filter(|path| !is_argument_of_another_type(path))
        .filter_map(|path| type_root(&ast::Type::PathType(path)))
        .any(|root| {
            root.starts_with(char::is_uppercase)
                || crate_is_foreign(&root, &function.file, index)
                || name_is_foreign(&root, &function.file, index)
        })
}

/// Whether `path` is an argument of a type other than `Option` or `Result`:
/// `J::IntoIter` in `Interleave<Self, J::IntoIter>`.
fn is_argument_of_another_type(path: &ast::PathType) -> bool {
    path.syntax()
        .ancestors()
        .filter_map(ast::GenericArgList::cast)
        .any(|list| {
            !list
                .syntax()
                .parent()
                .and_then(ast::PathSegment::cast)
                .and_then(|segment| segment.name_ref())
                .is_some_and(|name| matches!(name.text(), "Option" | "Result"))
        })
}

/// Whether `function` takes `self` itself, not a reference to it.
fn takes_self_by_value(function: &FunctionSummary) -> bool {
    function.item.has_self_param
        && declaration(function)
            .and_then(|item| item.param_list())
            .and_then(|list| list.self_param())
            .is_none_or(|parameter| parameter.amp_token().is_none())
}

fn first_argument_is_zero(call: &ast::MethodCallExpr) -> bool {
    call.arg_list()
        .and_then(|list| list.args().next())
        .is_some_and(|argument| {
            let text = argument.syntax().text().to_string();
            text.split(['u', 'i', '_']).next() == Some("0")
        })
}

/// Whether `krate` starts a path into another crate as seen from `file`.
fn crate_is_foreign(krate: &str, file: &std::path::Path, index: &RustIndex) -> bool {
    matches!(krate, "std" | "core" | "alloc")
        || index
            .member_crates
            .foreign_dependency_names(file)
            .foreign
            .contains(krate)
}

/// Whether `file` imports `name` from another crate.
fn name_is_foreign(name: &str, file: &std::path::Path, index: &RustIndex) -> bool {
    let key = format!("returned value: {name} is foreign in {}", file.display());
    index
        .call_identity_memos
        .workspace_import_fact(&key, || imports_from_another_crate(name, file, index))
}

fn imports_from_another_crate(name: &str, file: &std::path::Path, index: &RustIndex) -> bool {
    let Some(file_facts) = index.files().get(file) else {
        return false;
    };
    let source: &str = file_facts.data().source.as_ref();
    if !source.contains(name) {
        return false;
    }
    let code = crate::analysis::extract::mask_comments_and_strings(source);
    code.split(';').any(|statement| {
        let Some(at) = statement.rfind("use ") else {
            return false;
        };
        let import = statement.get(at + 4..).unwrap_or_default().trim_start();
        let root: String = import
            .trim_start_matches(':')
            .chars()
            .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
            .collect();
        let from_std = matches!(root.as_str(), "std" | "core" | "alloc");
        (mentions_any(import, &[name]) && crate_is_foreign(&root, file, index))
            || (from_std && imports_everything_of_a_module(import))
    })
}

/// Whether `import` holds a `module::*`. An enum's `*` brings its variants and
/// no type or function, and the prelude yields to the file's own names.
fn imports_everything_of_a_module(import: &str) -> bool {
    import.match_indices('*').any(|(at, _)| {
        let before = import.get(..at).unwrap_or_default().trim_end();
        let holder = before
            .trim_end_matches("::")
            .rsplit(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .next()
            .unwrap_or_default();
        !holder.starts_with(char::is_uppercase) && !before.contains("prelude")
    })
}

fn mentions_any(text: &str, names: &[&str]) -> bool {
    text.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .any(|word| names.contains(&word))
}

/// The path a call names.
fn callee(call: &ast::CallExpr) -> Option<ast::Path> {
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    callee.path()
}

/// `std` in `std::iter::once`.
fn first_segment(mut path: ast::Path) -> Option<String> {
    while let Some(outer) = path.qualifier() {
        path = outer;
    }
    Some(path.segment()?.syntax().text().to_string())
}

/// `Days::from_start` as `(Some("Days"), "from_start")`.
fn called_path(call: &ast::CallExpr) -> Option<(Option<String>, String)> {
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let path = callee.path()?;
    let text = |segment: ast::PathSegment| Some(segment.name_ref()?.text().to_string());
    let name = path.segment().and_then(text)?;
    let holder = path
        .qualifier()
        .and_then(|holder| holder.segment())
        .and_then(text);
    Some((holder, name))
}

/// The test with each [`EVALUATES`] macro spelled like a
/// call, `assert_eq_(`, so that the operands of
/// `assert_eq!` parse as expressions at their own offsets.
fn macros_as_calls(body: &str) -> String {
    let parsed = SourceFile::parse(body, Edition::CURRENT).tree();
    let mut text = body.to_string();
    let tokens: Vec<_> = parsed
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    for around in tokens.windows(3) {
        let [name, bang, open] = around else {
            continue;
        };
        if bang.text() == "!"
            && open.text() == "("
            && name.text_range().end() == bang.text_range().start()
            && EVALUATES.contains(&name.text())
        {
            let at = usize::from(bang.text_range().start());
            text.replace_range(at..at + 1, "_");
        }
    }
    text
}

/// Whether some file imports another item under `name`:
/// `pub use crate::fixed::small as days;`.
fn is_an_alias(name: &str, index: &RustIndex) -> bool {
    let renamed = format!(" as {name}");
    let key = format!("returned value: {name} is an alias");
    index.call_identity_memos.workspace_import_fact(&key, || {
        index.files().values().any(|file| {
            let source: &str = file.data().source.as_ref();
            source.match_indices(renamed.as_str()).any(|(at, _)| {
                source
                    .get(at + renamed.len()..)
                    .and_then(|rest| rest.chars().next())
                    .is_none_or(|next| !next.is_alphanumeric() && next != '_')
            })
        })
    })
}

fn type_is_declared_once(name: &str, index: &RustIndex) -> bool {
    let key = format!("returned value: {name} is declared once");
    index
        .call_identity_memos
        .workspace_import_fact(&key, || declarations_of_type(name, index) == 1)
}

fn declarations_of_type(name: &str, index: &RustIndex) -> usize {
    index
        .files()
        .values()
        .filter(|file| file.data().source.contains(name))
        .map(|file| {
            let source = &file.data().source;
            let masked = crate::analysis::extract::mask_comments_and_strings(source);
            let words: Vec<&str> = masked
                .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                .filter(|word| !word.is_empty())
                .collect();
            words
                .windows(2)
                .filter(|pair| {
                    matches!(pair[0], "struct" | "enum" | "union" | "type" | "as")
                        && pair[1] == name
                })
                .count()
        })
        .sum()
}

fn container_type(function: &FunctionSummary) -> Option<&str> {
    match &function.item.container {
        FunctionContainer::Inherent { self_ty } | FunctionContainer::TraitImpl { self_ty, .. } => {
            Some(outer_name(self_ty))
        }
        _ => None,
    }
}

/// `fn days(&self) -> Days` of a function's text.
fn signature(function: &FunctionSummary) -> &str {
    let body: &str = function.body.as_ref();
    body.split('{').next().unwrap_or(body)
}

fn declaration(function: &FunctionSummary) -> Option<ast::Fn> {
    // A required trait method ends in `;`, which parses only inside a trait.
    let text = format!(
        "trait Holder {{ {} {{}} }}",
        signature(function).trim_end().trim_end_matches(';')
    );
    SourceFile::parse(&text, Edition::CURRENT)
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
}

fn declared_return(function: &FunctionSummary) -> Option<ast::Type> {
    declaration(function)?.ret_type()?.ty()
}

/// Whether the text after `->` spells `wanted`, or `Self` where that is it.
fn may_return(function: &FunctionSummary, wanted: &str) -> bool {
    signature(function).split_once("->").is_some_and(|(_, ty)| {
        ty.contains(wanted) || (ty.contains("Self") && container_type(function) == Some(wanted))
    })
}

/// Whether `function` declares to return `wanted`, or `Self` where that is
/// the type, inside exactly `wrappers` layers of `Option` or `Result`.
fn returns(function: &FunctionSummary, wanted: &str, wrappers: usize) -> bool {
    if !may_return(function, wanted) {
        return false;
    }
    let Some(mut layer) = declared_return(function) else {
        return false;
    };
    for _ in 0..wrappers {
        let inner = last_segment(&layer)
            .filter(|segment| {
                segment
                    .name_ref()
                    .is_some_and(|name| matches!(name.text(), "Option" | "Result"))
            })
            .and_then(|segment| segment.generic_arg_list())
            .and_then(|list| {
                list.generic_args().find_map(|arg| match arg {
                    ast::GenericArg::TypeArg(arg) => arg.ty(),
                    _ => None,
                })
            });
        let Some(inner) = inner else {
            return false;
        };
        layer = inner;
    }
    let Some(name) = last_segment(&layer).and_then(|segment| segment.name_ref()) else {
        return false;
    };
    name.text() == wanted || (name.text() == "Self" && container_type(function) == Some(wanted))
}

fn last_segment(ty: &ast::Type) -> Option<ast::PathSegment> {
    let ast::Type::PathType(path) = ty else {
        return None;
    };
    path.path()?.segment()
}

/// `std` in `std::vec::Drain<'_, u32>`; `None` for a bare name.
fn type_root(ty: &ast::Type) -> Option<String> {
    let ast::Type::PathType(path) = ty else {
        return None;
    };
    let mut path = path.path()?.qualifier()?;
    while let Some(outer) = path.qualifier() {
        path = outer;
    }
    Some(path.segment()?.syntax().text().to_string())
}

/// `Days` in `crate::Days<'a>`.
fn outer_name(ty: &str) -> &str {
    let head = ty.split('<').next().unwrap_or(ty);
    head.rsplit("::").next().unwrap_or(head).trim()
}
