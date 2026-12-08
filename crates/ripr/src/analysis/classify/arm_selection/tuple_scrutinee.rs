//! #17419 (2): a `match` whose scrutinee is a tuple of the owner's bare
//! parameters (`match (a, b) { (Some(0), None) | (None, Some(0)) => .. }`).
//!
//! Each tuple pattern is read component by component with the same heads a
//! single scrutinee uses, and a direct owner call supplies one input per
//! component from the arguments at the parameters' positions. A tuple
//! alternative selects the input only when every component selects it, and
//! rules the input out when any component provably does not match. Any
//! other mix stays `Unknown`.
//!
//! A component may also project a positional field of a tuple-typed
//! parameter (`match (a.1, b.1)`, step 4): the call's argument must then be
//! a tuple literal, whose entry at that index is the component's input.
//!
//! Components are judged without a scrutinee type: a qualified or
//! path-rooted input component, or an uncased name (`Kind::A`), reads as
//! unreadable, and a pattern component that may name a constant is demoted
//! like a top-level binding.

use super::super::reveal::{matching_parenthesis, split_top_level_arguments};
use super::{
    ArmSelection, PatternHead, input_head, input_path_root, input_qualifier, is_identifier,
    is_variant_name, judge_alternative, parameter_may_change_in,
};

/// One component of a tuple scrutinee: a plain parameter, or a positional
/// field of one (`a.1`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ScrutineeComponent<'a> {
    pub(super) name: &'a str,
    pub(super) projection: Option<usize>,
}

/// The components of a scrutinee written as `(a, b, ..)` or `(a.1, b.1)`:
/// two or more distinct plain lowercase names, each optionally followed by
/// one positional field. `self`, named fields, calls, nested tuples and a
/// trailing comma are not read.
pub(super) fn scrutinee_parameters(scrutinee: &str) -> Option<Vec<ScrutineeComponent<'_>>> {
    let inner = scrutinee.trim().strip_prefix('(')?.strip_suffix(')')?;
    let entries = split_top_level_arguments(inner)?;
    if entries.len() < 2 {
        return None;
    }
    let mut seen = Vec::with_capacity(entries.len());
    for entry in entries {
        let (name, projection) = match entry.split_once('.') {
            Some((name, index)) => {
                if index.is_empty() || !index.bytes().all(|byte| byte.is_ascii_digit()) {
                    return None;
                }
                (name, Some(index.parse().ok()?))
            }
            None => (entry, None),
        };
        let component = ScrutineeComponent { name, projection };
        if !is_identifier(name)
            || is_variant_name(name)
            || name == "self"
            || seen.contains(&component)
        {
            return None;
        }
        seen.push(component);
    }
    Some(seen)
}

/// Whether the owner's one-line signature declares `name` with a tuple type
/// taken by value or shared reference (`a: (u32, Option<u32>)`,
/// `a: &(u32, u32)`), so `name.N` is that tuple's entry.
pub(super) fn parameter_is_tuple(signature: &str, name: &str) -> bool {
    let Some(open) = signature.find('(') else {
        return false;
    };
    let Some(close) = matching_parenthesis(signature, open) else {
        return false;
    };
    let Some(entries) = split_top_level_arguments(&signature[open + 1..close]) else {
        return false;
    };
    entries.into_iter().any(|entry| {
        entry.split_once(':').is_some_and(|(pattern, ty)| {
            let ty = ty.trim();
            let ty = ty.strip_prefix('&').map_or(ty, str::trim_start);
            pattern.trim() == name && components_of(ty).is_some()
        })
    })
}

/// The components of a tuple alternative or input written as `(x, y, ..)`
/// with at least two entries. A parenthesized single pattern (`(x)`), a
/// one-tuple (`(x,)`) and a `..` rest are not read.
pub(super) fn components_of(text: &str) -> Option<Vec<&str>> {
    let inner = text.trim().strip_prefix('(')?.strip_suffix(')')?;
    let entries = split_top_level_arguments(inner)?;
    (entries.len() >= 2
        && entries
            .iter()
            .all(|entry| !entry.is_empty() && *entry != ".."))
    .then_some(entries)
}

/// A tuple pattern alternative, its components read by `pattern_head`.
pub(super) fn tuple_pattern(
    alternative: &str,
    pattern_head: fn(&str) -> PatternHead,
) -> Option<PatternHead> {
    Some(PatternHead::Tuple(
        components_of(alternative)?
            .into_iter()
            .map(pattern_head)
            .collect(),
    ))
}

/// A tuple input as one owner call passes it (`(None, Some(0))`, built from
/// the call's arguments), each component read as a literal or an unqualified
/// constructor of literals. Anything else in a component reads as
/// `Opaque`, which no pattern component selects.
pub(super) fn tuple_input(input: &str) -> PatternHead {
    let Some(entries) = components_of(input) else {
        return PatternHead::Opaque;
    };
    PatternHead::Tuple(
        entries
            .into_iter()
            .map(|entry| {
                if input_qualifier(entry).is_some() || input_path_root(entry).is_some() {
                    return PatternHead::Opaque;
                }
                match input_head(entry) {
                    head @ (PatternHead::Literal(_) | PatternHead::Variant { .. }) => head,
                    _ => PatternHead::Opaque,
                }
            })
            .collect(),
    )
}

/// The input text a call passes for the tuple scrutinee: the arguments at
/// `positions`, in the scrutinee's order. A projected component takes the
/// entry of a tuple-literal argument; any other argument keeps the projection
/// written out (`a.1`), which reads as unreadable.
pub(super) fn call_tuple_input(
    arguments: &[&str],
    positions: &[(usize, Option<usize>)],
) -> Option<String> {
    let entries = positions
        .iter()
        .map(|(position, projection)| {
            let argument = arguments.get(*position)?.trim();
            Some(match projection {
                None => argument.to_string(),
                Some(index) => components_of(argument)
                    .and_then(|entries| entries.get(*index).map(|entry| entry.to_string()))
                    .unwrap_or_else(|| format!("{argument}.{index}")),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(format!("({})", entries.join(", ")))
}

/// Any component that provably does not match rules the alternative out;
/// every component selecting selects it; anything else is `Unknown`.
pub(super) fn judge_tuple(patterns: &[PatternHead], inputs: &[PatternHead]) -> ArmSelection {
    if patterns.len() != inputs.len() {
        return ArmSelection::Unknown;
    }
    let mut selection = ArmSelection::Selects;
    for (pattern, input) in patterns.iter().zip(inputs) {
        match judge_alternative(pattern, input) {
            ArmSelection::SelectsOther => return ArmSelection::SelectsOther,
            ArmSelection::Unknown => selection = ArmSelection::Unknown,
            ArmSelection::Selects => {}
        }
    }
    selection
}

/// Applies `change` to a head and, for a tuple, to each component.
pub(super) fn for_each_head(head: &mut PatternHead, change: &mut dyn FnMut(&mut PatternHead)) {
    if let PatternHead::Tuple(components) = head {
        for component in components {
            for_each_head(component, change);
        }
    } else {
        change(head);
    }
}

/// Whether any tuple parameter may hold something other than the caller's
/// argument when the match reads it. The `match (a, b) {` scrutinee itself
/// is blanked first, since `parameter_may_change` reads a name after `(` or
/// `,` as a possible pattern position.
pub(super) fn parameters_may_change(
    body: &str,
    scrutinee: &str,
    parameters: &[(&str, bool)],
) -> bool {
    let mut blanked = body.to_string();
    let mut from = 0;
    while let Some(found) = blanked[from..].find(scrutinee).map(|offset| from + offset) {
        let end = found + scrutinee.len();
        if blanked[..found].trim_end().ends_with("match")
            && blanked[end..].trim_start().starts_with('{')
        {
            blanked.replace_range(found..end, &" ".repeat(scrutinee.len()));
        }
        from = end;
    }
    parameters
        .iter()
        .any(|(name, mutable)| parameter_may_change_in(&blanked, name, *mutable))
}

#[cfg(test)]
mod tests {
    use super::super::{ArmSelection, pattern_head};
    use super::*;

    fn names(scrutinee: &str) -> Option<Vec<(&str, Option<usize>)>> {
        scrutinee_parameters(scrutinee).map(|components| {
            components
                .iter()
                .map(|component| (component.name, component.projection))
                .collect()
        })
    }

    fn judge(pattern: &str, input: &str) -> ArmSelection {
        judge_alternative(&pattern_head(pattern), &tuple_input(input))
    }

    #[test]
    fn a_tuple_scrutinee_names_only_distinct_plain_parameters() {
        assert_eq!(names("(a, b)"), Some(vec![("a", None), ("b", None)]));
        assert_eq!(
            names("(a,b,c)"),
            Some(vec![("a", None), ("b", None), ("c", None)])
        );
        assert_eq!(names("(a)"), None);
        assert_eq!(names("(a,)"), None);
        assert_eq!(names("(a, a)"), None);
        assert_eq!(names("(self, b)"), None);
        assert_eq!(names("(a, f(b))"), None);
        assert_eq!(names("a"), None);
    }

    #[test]
    fn a_tuple_scrutinee_may_project_positional_fields() {
        assert_eq!(
            names("(a.1, b.1)"),
            Some(vec![("a", Some(1)), ("b", Some(1))])
        );
        assert_eq!(
            names("(a.0, a.1)"),
            Some(vec![("a", Some(0)), ("a", Some(1))])
        );
        assert_eq!(names("(a.1, a.1)"), None);
        assert_eq!(names("(a.x, b)"), None);
        assert_eq!(names("(a.1.0, b)"), None);
        assert_eq!(names("(a., b)"), None);
        assert!(parameter_is_tuple(
            "pub fn mul(a: (usize, Option<usize>), b: u8) -> u8 {",
            "a"
        ));
        assert!(parameter_is_tuple("fn f(a: &(u8, u8)) {", "a"));
        assert!(!parameter_is_tuple("fn f(a: &mut (u8, u8)) {", "a"));
        assert!(!parameter_is_tuple("fn f(a: Pair) {", "a"));
        assert!(!parameter_is_tuple("fn f(a: (u8, u8)) {", "b"));
    }

    #[test]
    fn a_projected_component_reads_the_tuple_literal_entry() {
        assert_eq!(
            call_tuple_input(
                &["(3, None)", "(0, Some(0))"],
                &[(0, Some(1)), (1, Some(1))]
            ),
            Some("(None, Some(0))".to_string())
        );
        // A non-literal argument keeps its projection, which reads as unreadable.
        assert_eq!(
            call_tuple_input(&["a", "(0, Some(0))"], &[(0, Some(1)), (1, Some(1))]),
            Some("(a.1, Some(0))".to_string())
        );
        assert_eq!(
            call_tuple_input(&["(3, None)"], &[(0, Some(5)), (0, None)]),
            Some("((3, None).5, (3, None))".to_string())
        );
        assert_eq!(call_tuple_input(&["x"], &[(1, None), (0, None)]), None);
    }

    #[test]
    fn a_tuple_alternative_selects_only_when_every_component_does() {
        assert_eq!(
            judge("(None, Some(0))", "(None, Some(0))"),
            ArmSelection::Selects
        );
        assert_eq!(
            judge("(_, Some(0))", "(Some(4), Some(0))"),
            ArmSelection::Selects
        );
        assert_eq!(
            judge("(Some(x), Some(y))", "(Some(2), Some(3))"),
            ArmSelection::Selects
        );
        // One component that cannot match rules the whole alternative out,
        // even beside an unreadable component.
        assert_eq!(
            judge("(Some(0), None)", "(None, Some(0))"),
            ArmSelection::SelectsOther
        );
        assert_eq!(
            judge("(Some(x), Some(y))", "(None, n)"),
            ArmSelection::SelectsOther
        );
        assert_eq!(
            judge("(None, Some(0))", "(None, Some(1))"),
            ArmSelection::SelectsOther
        );
        assert_eq!(judge("_", "(None, Some(0))"), ArmSelection::Selects);
    }

    #[test]
    fn an_unreadable_tuple_component_stays_unknown() {
        assert_eq!(judge("(None, Some(0))", "(None, n)"), ArmSelection::Unknown);
        assert_eq!(
            judge("(None, Some(0))", "(None, other::Some(0))"),
            ArmSelection::Unknown
        );
        assert_eq!(
            judge("(None, Some(0))", "(None, Kind::A)"),
            ArmSelection::Unknown
        );
        assert_eq!(
            judge("(None, Some(0), _)", "(None, Some(0))"),
            ArmSelection::Unknown
        );
        assert_eq!(
            judge("(None, ..)", "(None, Some(0))"),
            ArmSelection::Unknown
        );
        assert_eq!(judge("(x)", "(None, Some(0))"), ArmSelection::Unknown);
    }

    #[test]
    fn the_scrutinee_itself_is_not_a_rebinding() {
        let body = "    match (a, b) {\n        (Some(0), None) => 1,\n        _ => 0,\n    }\n}";
        assert!(!parameters_may_change(
            body,
            "(a, b)",
            &[("a", false), ("b", false)]
        ));
        let rebound = "    let a = a.or(b);\n    match (a, b) {\n        _ => 0,\n    }\n}";
        assert!(parameters_may_change(
            rebound,
            "(a, b)",
            &[("a", false), ("b", false)]
        ));
        assert!(parameters_may_change(
            body,
            "(a, b)",
            &[("a", true), ("b", false)]
        ));
    }
}
