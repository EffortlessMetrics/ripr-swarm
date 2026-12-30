//! Keywords a parametrized test passes as `**NAME`, where `NAME` is a
//! parametrize argname and every case spells its keywords as a dict literal
//! (#21647):
//!
//! ```python
//! @pytest.mark.parametrize("items, kwargs, expected", [
//!     (["a", "b"], {"max_items": 1}, "a"),
//! ])
//! def test_opts(items, kwargs, expected):
//!     assert natural(items, **kwargs) == expected
//! ```
//!
//! Each case then runs the call its dict spells (`natural(items,
//! max_items=1)`), so the call is read once per case with the keywords
//! written out. Any other unpack stays undecidable.

use crate::analysis::language::python::rustpython_substrate::{Mode, parse};
use rustpython_parser::ast::{Constant, Expr, Mod, Ranged};

use super::super::PythonTest;
use super::{
    call_segment_keyword_name, case_name_may_be_rebound, is_python_identifier_char,
    length_boundary, literal_value, split_top_level_args, test_body_after_header,
    test_body_binds_local,
};

/// The call's argument list once per parametrize case, with the `**NAME`
/// segment replaced by that case's keywords. None unless:
///
/// - the list holds exactly one unpack and it is `**NAME`;
/// - `NAME` is an argname of every case, and the test body binds it nowhere
///   and names it nowhere else;
/// - the test takes no fixture and carries no decorator but inline
///   parametrize marks ([`only_the_decorator_supplies_arguments`]), so
///   nothing else holds the dict before the call;
/// - the body has no branch, loop or early exit under which a case could
///   skip the call ([`body_may_skip_the_call`]), and the statement holding the
///   call opens the body with nothing called before it
///   ([`call_opens_the_body`]);
/// - every case's value is a dict display whose keys are distinct string
///   literals spelling identifiers, none repeating a keyword written at the
///   call (Python refuses that call), and whose values are scalar literals
///   (a name in the decorator is read in module scope, not at the call);
/// - at least one case's dict holds a key. A table of empty dicts sets no
///   keyword, so it is no reason to read the call.
pub(super) fn case_keyword_arglists(test: &PythonTest, arglist: &str) -> Option<Vec<String>> {
    let parametrize = test.parametrize.as_ref()?;
    if !only_the_decorator_supplies_arguments(test, parametrize) || body_may_skip_the_call(test) {
        return None;
    }
    let segments: Vec<&str> = split_top_level_args(arglist)
        .into_iter()
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .collect();
    if segments.iter().any(|segment| segment.contains('#')) {
        return None;
    }
    let mut unpacks = segments.iter().filter(|segment| segment.starts_with('*'));
    let name = unpacks.next()?.strip_prefix("**")?.trim();
    if unpacks.next().is_some()
        || name.is_empty()
        || name.starts_with(|ch: char| ch.is_ascii_digit())
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        || !parametrize.binds(name)
        || test_body_binds_local(test, name)
        || case_name_may_be_rebound(&test.body_text, name)
        || !length_boundary::named_once(&test.body_text, name)
        || !call_opens_the_body(test, name)
    {
        return None;
    }
    let written: Vec<&str> = segments
        .iter()
        .filter_map(|segment| call_segment_keyword_name(segment))
        .collect();
    let mut any_keyword = false;
    let arglists: Option<Vec<String>> = parametrize
        .cases
        .iter()
        .map(|case| {
            let keywords = literal_keywords(case.get(name)?)?;
            any_keyword |= !keywords.is_empty();
            if keywords
                .iter()
                .any(|(keyword, _)| written.contains(&keyword.as_str()))
            {
                return None;
            }
            let spelled: Vec<String> = segments
                .iter()
                .flat_map(|segment| {
                    if segment.starts_with("**") {
                        keywords
                            .iter()
                            .map(|(keyword, value)| format!("{keyword}={value}"))
                            .collect()
                    } else {
                        vec![(*segment).to_string()]
                    }
                })
                .collect();
            Some(spelled.join(", "))
        })
        .collect();
    arglists.filter(|_| any_keyword)
}

/// Whether nothing but the inline parametrize decorators stands between the
/// case table and the test body. The dict a case passes is one mutable
/// object: a fixture the test requests can take the same argname and change
/// it, a wrapping decorator can edit the keyword arguments, a mark shared
/// through a name hands the same dict to another test first, an `ids=`
/// callable receives each value, and a class can carry marks of its own
/// (#21647 review). So the test is a module-level function, every parameter
/// it takes is a parametrize argname, and its decorators are plain inline
/// parametrize calls (`PythonParametrizeCases::inline_only`).
fn only_the_decorator_supplies_arguments(
    test: &PythonTest,
    parametrize: &super::super::parametrize::PythonParametrizeCases,
) -> bool {
    let argnames = parametrize.argnames();
    parametrize.inline_only
        && test.qualified_name == test.name
        && test.fixtures.iter().all(|name| argnames.contains(name))
}

/// Whether the test body holds a construct under which one case may not run
/// the call (`if run:` over another argname, a loop, an early `return`). The
/// rows are read per case, and a case that skips the call is no input to it
/// (#21647 review). The words are matched in the body text, so a
/// comprehension or a conditional expression refuses as well.
fn body_may_skip_the_call(test: &PythonTest) -> bool {
    let Some(body) = test_body_after_header(&test.body_text) else {
        return true;
    };
    [
        "if", "elif", "else", "for", "while", "try", "except", "return", "match", "raise", "break",
        "continue", "skip", "skipif", "xfail", "and", "or", "lambda", "def",
    ]
    .iter()
    .any(|word| {
        body.match_indices(word).any(|(at, _)| {
            !body[..at].ends_with(is_python_identifier_char)
                && !body[at + word.len()..].starts_with(is_python_identifier_char)
        })
    })
}

/// Whether the statement passing `**name` is the first thing the test body
/// does, with nothing evaluated before the call: the body opens with `assert`
/// and no call closes before `**name`. A helper called first
/// (`require(flag)`, a column holding `pytest.skip`) can end a case before
/// the call with no branch word in the body (#21647 review).
fn call_opens_the_body(test: &PythonTest, name: &str) -> bool {
    let Some(body) = test_body_after_header(&test.body_text) else {
        return false;
    };
    let unpack = format!("**{name}");
    body.find(&unpack).is_some_and(|at| {
        let before = body[..at].trim_start();
        before.starts_with("assert ") && !before.contains(')')
    })
}

/// The `(keyword, value text)` pairs of a dict display fit to stand at a call
/// as `keyword=value`.
fn literal_keywords(text: &str) -> Option<Vec<(String, String)>> {
    let text = text.trim();
    let Mod::Expression(expression) = parse(text, Mode::Expression, "<case>").ok()? else {
        return None;
    };
    let Expr::Dict(dict) = expression.body.as_ref() else {
        return None;
    };
    let mut keywords: Vec<(String, String)> = Vec::new();
    for (key, value) in dict.keys.iter().zip(&dict.values) {
        // A `**other` entry has no key.
        let Some(Expr::Constant(key)) = key.as_ref() else {
            return None;
        };
        let Constant::Str(keyword) = &key.value else {
            return None;
        };
        if keyword.is_empty()
            || keyword.starts_with(|ch: char| ch.is_ascii_digit())
            || !keyword
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            || keywords.iter().any(|(seen, _)| seen == keyword)
        {
            return None;
        }
        let value =
            text.get(usize::from(value.range().start())..usize::from(value.range().end()))?;
        // The argument splitter does not follow a triple-quoted string.
        if value.contains("\"\"\"") || value.contains("'''") {
            return None;
        }
        literal_value(value)?;
        keywords.push((keyword.clone(), value.to_string()));
    }
    Some(keywords)
}
