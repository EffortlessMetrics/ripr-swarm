//! Tests that hold a value whose trait method changed.
//!
//! `v.interleave_shortest(w)` gives a test an `InterleaveShortest`, and a
//! `for` loop, an adapter or a generic helper then runs its `next` or
//! `size_hint` with no call that names them. ripr does not follow the value,
//! so "no test is seen calling `size_hint`" is a limit of ripr there. This
//! module only finds such a test; it credits none and changes no class
//! (RIPR-SPEC-0114).

use super::oracles::PropertyMacroMentionIndex;
use crate::analysis::classify::{contains_as_whole_word, is_ignored};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionContainer, TestFact};
use crate::analysis::rust_index::{self, FunctionSummary, RustIndex};
use crate::domain::{Finding, OracleKind, RelatedTest, StaticLimitKind};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A test that holds a value of the changed method's type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct HeldValue {
    test: String,
    file: PathBuf,
    line: usize,
    trait_name: String,
    self_type: String,
    /// The function that made the value, or `None` when the test names the
    /// type itself.
    maker: Option<String>,
    /// Whether the test is known to hold the value. When it is not, the test
    /// calls a method of the changed name on a value of a type not read here.
    holds_it: bool,
    /// Whether the test also calls a method of the changed method's name.
    calls_the_name: bool,
    /// Whether the test compares a value exactly, so it is likelier than one
    /// that only checks for an error to notice a wrong line.
    compares_exactly: bool,
    /// How many other tests would answer to the same description.
    others: usize,
}

impl HeldValue {
    /// Whether the trait is not one of the four whose callers are known
    /// (iteration and formatting).
    pub(super) fn is_through_another_trait(&self) -> bool {
        !matches!(
            self.trait_name.as_str(),
            "Iterator" | "DoubleEndedIterator" | "ExactSizeIterator" | "Display"
        )
    }
}

/// How a test runs a method of the trait without naming it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dispatch {
    /// A loop, an adapter or a helper that takes any iterator.
    Iteration,
    /// `to_string()` or a formatting macro.
    Formatting,
    /// Code of this workspace that takes any value of the trait, as
    /// `dyn Trait`, `impl Trait` or a generic bound (#21495).
    Bound,
}

impl Dispatch {
    fn of_trait(name: &str, index: &RustIndex) -> Option<Self> {
        match name {
            "Iterator" | "DoubleEndedIterator" | "ExactSizeIterator" => Some(Self::Iteration),
            "Display" => Some(Self::Formatting),
            _ => taken_by_any_value(index, name).then_some(Self::Bound),
        }
    }

    /// Whether the test's code can run the trait at all. Every use of an
    /// iterator can; a value that is never formatted is a real gap.
    ///
    /// `hands_on` is whether the test calls anything besides the function that
    /// made its value; a value that goes nowhere runs no code of a bound.
    fn possible_in(self, code: &str, hands_on: bool) -> bool {
        const FORMATTERS: [&str; 7] = [
            "to_string",
            "format",
            "write",
            "writeln",
            "println",
            "print",
            "format_args",
        ];
        match self {
            Self::Iteration => true,
            Self::Bound => hands_on,
            Self::Formatting => FORMATTERS
                .iter()
                .any(|name| contains_as_whole_word(code, name)),
        }
    }
}

/// A test of the owner's own package that holds a value of the type
/// whose trait method `owner` is, and that no `own_reading` names. One that
/// calls a method of the owner's name comes first, then file and line order.
///
/// A test in `own_reading` is already judged by its own assertion. When such a
/// test holds the value, there is no unread test to point at, so nothing is
/// returned.
///
/// The test names the type, or calls a function whose every definition in the
/// index returns it. A type of the same name from another crate is a different
/// type (see [`names_own_type`]). A value bound with `let _ =` is dropped at once and is no
/// evidence.
///
/// `owner_file` is the changed file as the probe spells it, from the analysis
/// root; the package lookup does not read the index's own shorter paths.
pub(super) fn test_holding_the_value(
    index: &RustIndex,
    owner: &FunctionSummary,
    owner_file: &Path,
    packages: &PropertyMacroMentionIndex<'_>,
    own_reading: &[&RelatedTest],
) -> Option<HeldValue> {
    let FunctionContainer::TraitImpl {
        trait_path,
        self_ty,
        ..
    } = &owner.item.container
    else {
        return None;
    };
    let trait_name = type_name(trait_path)?;
    let self_type = type_name(self_ty)?;
    // A trait of the workspace may run a function without `self` on the type a
    // test's value fixes (`T::from_part(..)`).
    if (!owner.item.has_self_param && trait_name_is_std(trait_name))
        || rust_index::is_test_file(&owner.file)
    {
        return None;
    }
    let Some(dispatch) = Dispatch::of_trait(trait_name, index) else {
        return test_calling_the_name(index, owner, owner_file, packages, (trait_name, self_type));
    };
    let makers = functions_returning(index, self_type);
    let own_crates = own_crate_names(index, owner_file);
    let mut imports_another = BTreeMap::new();
    let holders: Vec<HeldValue> = index
        .tests()
        .iter()
        .filter(|test| !is_ignored(test) && packages.same_known_package(owner_file, &test.file))
        .filter_map(|test| {
            let maker = value_source(test, self_type, &makers, dispatch, &own_crates)?;
            if maker.is_none()
                && *imports_another
                    .entry(test.file.as_path())
                    .or_insert_with(|| {
                        index.files().get(&test.file).is_some_and(|facts| {
                            imports_from_another_crate(&facts.source, self_type, &own_crates)
                        })
                    })
            {
                return None;
            }
            Some(HeldValue {
                test: test.name.clone(),
                file: test.file.clone(),
                line: test.start_line,
                trait_name: trait_name.to_string(),
                self_type: self_type.to_string(),
                maker,
                holds_it: true,
                calls_the_name: test.calls.iter().any(|call| call.name == owner.name),
                compares_exactly: compares_exactly(test),
                others: 0,
            })
        })
        .collect();
    if holders.iter().any(|held| {
        own_reading.iter().any(|related| {
            related.name == held.test && related.file == held.file && related.line == held.line
        })
    }) {
        return None;
    }
    let held = likeliest(holders);
    if held.is_none() && dispatch == Dispatch::Bound {
        return test_calling_the_name(index, owner, owner_file, packages, (trait_name, self_type));
    }
    held
}

/// A test of the owner's package that calls a method of the owner's name on a
/// value whose type is not read here (`service.call(task)` on an
/// `impl Service`), so the call may run the owner (#21495).
///
/// Not for a trait of the standard library, nor for a method name its own types
/// have: a `.clone()` or `.get(..)` is on some other value nearly always. Rust
/// needs the trait in scope for the call, so the test's file must name it. A test that names another type with a method
/// of that name, or calls a function that returns one, is about that type.
fn test_calling_the_name(
    index: &RustIndex,
    owner: &FunctionSummary,
    owner_file: &Path,
    packages: &PropertyMacroMentionIndex<'_>,
    (trait_name, self_type): (&str, &str),
) -> Option<HeldValue> {
    if trait_name_is_std(trait_name)
        || method_name_is_common(&owner.name)
        || !owner.item.has_self_param
    {
        return None;
    }
    let method_call = format!(".{}(", owner.name);
    let mut callers: Vec<&TestFact> = index
        .tests()
        .iter()
        .filter(|test| test.calls.iter().any(|call| call.name == owner.name))
        .filter(|test| !is_ignored(test) && packages.same_known_package(owner_file, &test.file))
        .filter(|test| {
            let code: String = mask_comments_and_strings(&test.body)
                .split_whitespace()
                .collect();
            code.contains(&method_call)
        })
        .filter(|test| {
            index.files().get(&test.file).is_some_and(|facts| {
                facts.source.contains(trait_name)
                    && contains_as_whole_word(&mask_comments_and_strings(&facts.source), trait_name)
            })
        })
        .collect();
    if callers.is_empty() {
        return None;
    }
    let mut others: Vec<&str> = index
        .functions()
        .iter()
        .filter(|function| function.name == owner.name)
        .filter_map(|function| match &function.item.container {
            FunctionContainer::TraitImpl { self_ty, .. }
            | FunctionContainer::Inherent { self_ty } => type_name(self_ty),
            _ => None,
        })
        .filter(|name| *name != self_type)
        .collect();
    others.sort_unstable();
    others.dedup();
    let other_makers: Vec<&str> = others
        .iter()
        .flat_map(|name| functions_returning(index, name))
        .collect();
    callers.retain(|test| {
        let code = mask_comments_and_strings(&test.body);
        !others
            .iter()
            .any(|name| contains_as_whole_word(&code, name))
            && !test
                .calls
                .iter()
                .any(|call| other_makers.contains(&call.name.as_str()))
    });
    let callers = callers
        .into_iter()
        .map(|test| HeldValue {
            test: test.name.clone(),
            file: test.file.clone(),
            line: test.start_line,
            trait_name: trait_name.to_string(),
            self_type: self_type.to_string(),
            maker: None,
            holds_it: false,
            calls_the_name: true,
            compares_exactly: compares_exactly(test),
            others: 0,
        })
        .collect();
    likeliest(callers)
}

/// The test of `found` most likely to notice the change: one that calls a
/// method of the changed name, then one that compares a value exactly, then
/// file and line order. It keeps the number of the others, so the advice does
/// not ask for a new test while one of them may already catch the edit.
fn likeliest(found: Vec<HeldValue>) -> Option<HeldValue> {
    let others = found.len().checked_sub(1)?;
    let rank = |held: &HeldValue| (!held.calls_the_name, !held.compares_exactly);
    found
        .into_iter()
        .min_by(|a, b| (rank(a), &a.file, a.line).cmp(&(rank(b), &b.file, b.line)))
        .map(|held| HeldValue { others, ..held })
}

fn compares_exactly(test: &TestFact) -> bool {
    test.assertions.iter().any(|assertion| {
        matches!(
            assertion.kind,
            OracleKind::ExactValue | OracleKind::WholeObjectEquality | OracleKind::Snapshot
        )
    })
}

/// Whether the workspace declares the trait `name` and some code outside the
/// tests takes any value of it.
fn taken_by_any_value(index: &RustIndex, name: &str) -> bool {
    let declaration = format!("trait {name}");
    // Masking a file costs more than looking for a word in it, so only a file
    // with the word is masked, and a foreign trait masks none.
    let any_source = |word: &str, wanted: &dyn Fn(&str) -> bool| {
        index
            .files()
            .iter()
            .filter(|(path, facts)| !rust_index::is_test_file(path) && facts.source.contains(word))
            .any(|(_, facts)| wanted(&mask_comments_and_strings(&facts.source)))
    };
    any_source(&declaration, &|code| {
        contains_as_whole_word(code, &declaration)
    }) && any_source(name, &|code| names_a_bound(code, name))
}

/// Whether masked `code` writes `name` after `dyn`, after `impl` without a
/// `for` behind it, or in a bound (`T: Name`, `A + Name`).
fn names_a_bound(code: &str, name: &str) -> bool {
    let word = |c: char| c == '_' || c.is_alphanumeric();
    code.match_indices(name).any(|(at, _)| {
        let after = &code[at + name.len()..];
        if after.starts_with(word) || code[..at].ends_with(word) {
            return false;
        }
        // `a::b::Name` is read as `Name`.
        let before = code[..at]
            .trim_end_matches(|c: char| word(c) || c == ':')
            .len();
        if code[before..at].replace("::", "").contains(':') {
            return true;
        }
        let before = code[..before].trim_end();
        let keyword = |word_text: &str| {
            before
                .strip_suffix(word_text)
                .is_some_and(|rest| !rest.ends_with(word))
        };
        if keyword("dyn") || before.ends_with('+') {
            return true;
        }
        if keyword("impl") {
            let item = after.split(['{', ';', ',', ')']).next().unwrap_or("");
            return !contains_as_whole_word(item, "for");
        }
        before.ends_with(':') && !before.ends_with("::")
    })
}

/// Traits of the standard library that most code can call on many values.
fn trait_name_is_std(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "Add",
        "AddAssign",
        "AsMut",
        "AsRef",
        "BitAnd",
        "BitOr",
        "BitXor",
        "Borrow",
        "BorrowMut",
        "BufRead",
        "Clone",
        "Copy",
        "Debug",
        "Default",
        "Deref",
        "DerefMut",
        "Display",
        "Div",
        "DivAssign",
        "DoubleEndedIterator",
        "Drop",
        "Eq",
        "Error",
        "ExactSizeIterator",
        "Extend",
        "Fn",
        "FnMut",
        "FnOnce",
        "From",
        "FromIterator",
        "FromStr",
        "Future",
        "Hash",
        "Hasher",
        "Index",
        "IndexMut",
        "Into",
        "IntoFuture",
        "IntoIterator",
        "Iterator",
        "Mul",
        "MulAssign",
        "Neg",
        "Not",
        "Ord",
        "PartialEq",
        "PartialOrd",
        "Product",
        "Read",
        "Rem",
        "RemAssign",
        "Seek",
        "Shl",
        "Shr",
        "Sub",
        "SubAssign",
        "Sum",
        "ToOwned",
        "ToString",
        "TryFrom",
        "TryInto",
        "Write",
    ];
    NAMES.contains(&name)
}

/// Methods that `Vec`, `str`, maps, `Option`, `Result`, iterators or locks
/// have under the same name.
fn method_name_is_common(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "append", "as_ref", "as_str", "clear", "contains", "extend", "filter", "find", "first",
        "flush", "get", "get_mut", "insert", "is_empty", "iter", "join", "keys", "last", "len",
        "load", "lock", "map", "parse", "pop", "push", "read", "recv", "remove", "replace", "send",
        "split", "store", "take", "update", "values", "write",
    ];
    NAMES.contains(&name)
}

/// Names the limit and replaces the next step, which was written for a gap.
pub(super) fn apply_limit(finding: &mut Finding, method: &str, held: &HeldValue) {
    let HeldValue {
        test,
        trait_name,
        self_type,
        ..
    } = held;
    let place = format!(
        "{}:{}",
        held.file.display().to_string().replace('\\', "/"),
        held.line
    );
    let from = held
        .maker
        .as_ref()
        .map_or_else(String::new, |maker| format!(" from `{maker}`"));
    let (seen, unread) = if !held.holds_it {
        (
            format!(
                "`{test}` ({place}) calls a `{method}` on a value whose type ripr does not read, and `{self_type}` has that method through `{trait_name}`"
            ),
            "ripr does not read which value that call runs on",
        )
    } else if held.calls_the_name {
        (
            format!(
                "`{test}` ({place}) calls a `{method}` and has a value of type `{self_type}`{from}"
            ),
            "ripr does not read which value that call runs on",
        )
    } else {
        (
            format!(
                "No test calls `{method}` directly, but `{test}` ({place}) has a value of type `{self_type}`{from}, and code that uses it through `{trait_name}` can run `{method}` without naming it"
            ),
            "ripr does not follow that value",
        )
    };
    let what_to_do = if held.others == 0 {
        "Read it. If it would not fail when this line is wrong, add a test that would.".to_string()
    } else {
        let others = match (held.others, held.holds_it) {
            (1, true) => format!("1 more has a value of type `{self_type}`"),
            (1, false) => format!("1 more calls a `{method}`"),
            (count, true) => format!("{count} more have a value of type `{self_type}`"),
            (count, false) => format!("{count} more call a `{method}`"),
        };
        format!(
            "Open it, check whether it reaches the changed code, and inspect other existing tests: {others}. Add a test only if none of them would fail when this line is wrong."
        )
    };
    finding.static_limit_kind = Some(StaticLimitKind::RustTraitDispatchUnresolved);
    super::replace_unresolved_reach_advice(
        finding,
        format!(
            "{seen}. ripr cannot tell whether that test would notice this change. {what_to_do}"
        ),
    );
    finding.evidence.push(format!("{seen}. {unread}."));
}

/// Where the test gets its value: `Some(None)` when it names the type,
/// `Some(Some(function))` when it calls one that returns it.
fn value_source(
    test: &TestFact,
    self_type: &str,
    makers: &[&str],
    dispatch: Dispatch,
    own_crates: &[String],
) -> Option<Option<String>> {
    let maker = test
        .calls
        .iter()
        .filter(|call| !call.text.trim_start().starts_with("let _ ="))
        .find(|call| makers.contains(&call.name.as_str()))
        .map(|call| call.name.clone());
    if maker.is_none() && !test.body.contains(self_type) {
        return None;
    }
    let code = mask_comments_and_strings(&test.body);
    let hands_on = test.calls.iter().any(|call| {
        Some(&call.name) != maker.as_ref()
            && call.name != self_type
            && call.name != test.name
            && !code.contains(&format!("{}!", call.name))
    });
    if !dispatch.possible_in(&code, hands_on) {
        return None;
    }
    if maker.is_some() {
        return Some(maker);
    }
    names_own_type(&code, self_type, own_crates).then_some(None)
}

/// The first path segments that stay in the owner's own package.
fn own_crate_names(index: &RustIndex, owner_file: &Path) -> Vec<String> {
    let package_directory = owner_file
        .ancestors()
        .find(|directory| directory.ends_with("src"))
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().replace('-', "_"));
    ["crate", "self", "super"]
        .into_iter()
        .map(str::to_string)
        .chain(index.root_library_name.clone())
        .chain(package_directory)
        .collect()
}

/// Whether masked `code` names `self_type` plainly or through the owner's own
/// crate. In `foreign::Countdown { .. }` it is another crate's type, and where
/// the code declares a type of that name, the plain name is that one.
fn names_own_type(code: &str, self_type: &str, own_crates: &[String]) -> bool {
    let word = |c: char| c == '_' || c.is_alphanumeric();
    let declared_here = ["struct ", "enum ", "union ", "type "]
        .iter()
        .any(|keyword| contains_as_whole_word(code, &format!("{keyword}{self_type}")));
    code.match_indices(self_type).any(|(at, _)| {
        let before = &code[..at];
        if before.ends_with(word) || code[at + self_type.len()..].starts_with(word) {
            return false;
        }
        let Some(qualifier) = before.strip_suffix("::") else {
            return !declared_here;
        };
        let start = qualifier
            .rfind(|c: char| !word(c) && c != ':')
            .map_or(0, |end| {
                end + qualifier[end..].chars().next().map_or(0, char::len_utf8)
            });
        qualifier[start..]
            .trim_start_matches(':')
            .split("::")
            .next()
            .is_some_and(|head| own_crates.iter().any(|own| own == head))
    })
}

/// Whether a `use` of the test's file brings in `self_type` from another
/// crate, so its plain name there is that crate's type.
fn imports_from_another_crate(source: &str, self_type: &str, own_crates: &[String]) -> bool {
    if !source.contains(self_type) {
        return false;
    }
    mask_comments_and_strings(source)
        .split(';')
        .filter_map(|statement| {
            let (before, path) = statement.rsplit_once("use ")?;
            (!before.ends_with(|c: char| c == '_' || c.is_alphanumeric())).then_some(path)
        })
        .filter(|path| contains_as_whole_word(path, self_type))
        .filter_map(|path| path.trim().trim_start_matches(':').split("::").next())
        .any(|head| {
            head.chars().all(|c| c == '_' || c.is_alphanumeric())
                && !own_crates.iter().any(|own| own == head)
        })
}

/// Names of functions outside the tests whose every definition returns
/// `self_type`.
fn functions_returning<'a>(index: &'a RustIndex, self_type: &str) -> Vec<&'a str> {
    let production = || {
        index
            .functions()
            .iter()
            .filter(|function| !rust_index::is_test_file(&function.file))
    };
    let returns = |function: &FunctionSummary| {
        function.body.contains(self_type)
            && declared_return(&function.body).is_some_and(|name| name == self_type)
    };
    let mut names: Vec<&str> = production()
        .filter(|function| returns(function))
        .map(|function| function.name.as_str())
        .collect();
    names.sort_unstable();
    names.dedup();
    names.retain(|name| {
        production()
            .filter(|function| function.name == *name)
            .all(returns)
    });
    names
}

/// The name of the type a function's source declares as its return type.
fn declared_return(source: &str) -> Option<String> {
    let code = mask_comments_and_strings(source);
    let signature = code.split('{').next()?;
    let mut depth = 0usize;
    let mut previous = ' ';
    let mut parameters_end = None;
    let mut angle = 0usize;
    for (at, c) in signature.char_indices() {
        match c {
            '<' if depth == 0 => angle += 1,
            '>' if depth == 0 && previous != '-' => angle = angle.saturating_sub(1),
            '(' if angle == 0 => depth += 1,
            ')' if angle == 0 && depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    parameters_end = Some(at + 1);
                    break;
                }
            }
            _ => {}
        }
        previous = c;
    }
    let returned = signature.get(parameters_end?..)?.trim_start();
    type_name(returned.strip_prefix("->")?).map(str::to_string)
}

/// The last segment of a path type written plainly: `Foo` for `a::Foo<T>`.
/// A reference, tuple, slice, `impl` or `dyn` type gives nothing.
fn type_name(text: &str) -> Option<&str> {
    let head = text.trim().split('<').next()?;
    let head = head.split_whitespace().next()?;
    let name = head.rsplit("::").next()?;
    (name.starts_with(|c: char| c.is_ascii_uppercase())
        && name.chars().all(|c| c == '_' || c.is_alphanumeric())
        && head
            .chars()
            .all(|c| c == '_' || c == ':' || c.is_alphanumeric()))
    .then_some(name)
}
