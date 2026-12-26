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
use crate::domain::{Finding, RelatedTest, StaticLimitKind};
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
    /// Whether the test also calls a method of the changed method's name.
    calls_the_name: bool,
}

/// How a test runs a method of the trait without naming it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dispatch {
    /// A loop, an adapter or a helper that takes any iterator.
    Iteration,
    /// `to_string()` or a formatting macro.
    Formatting,
}

impl Dispatch {
    fn of_trait(name: &str) -> Option<Self> {
        match name {
            "Iterator" | "DoubleEndedIterator" | "ExactSizeIterator" => Some(Self::Iteration),
            "Display" => Some(Self::Formatting),
            _ => None,
        }
    }

    /// Whether the test's code can run the trait at all. Every use of an
    /// iterator can; a value that is never formatted is a real gap.
    fn possible_in(self, code: &str) -> bool {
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
    let dispatch = Dispatch::of_trait(trait_name)?;
    let self_type = type_name(self_ty)?;
    if !owner.item.has_self_param || rust_index::is_test_file(&owner.file) {
        return None;
    }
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
                calls_the_name: test.calls.iter().any(|call| call.name == owner.name),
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
    holders.into_iter().min_by(|a, b| {
        (!a.calls_the_name, &a.file, a.line).cmp(&(!b.calls_the_name, &b.file, b.line))
    })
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
    let (seen, unread) = if held.calls_the_name {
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
    finding.static_limit_kind = Some(StaticLimitKind::RustTraitDispatchUnresolved);
    super::replace_unresolved_reach_advice(
        finding,
        format!(
            "{seen}. ripr cannot tell whether that test would notice this change. Read it. If it would not fail when this line is wrong, add a test that would."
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
    if !dispatch.possible_in(&code) {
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
