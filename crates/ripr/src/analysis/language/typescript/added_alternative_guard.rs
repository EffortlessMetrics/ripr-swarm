//! #17417: a change that only adds an input-conditional alternative needs a
//! tested input that activates it.
//!
//! `["./", "../"].some((p) => s.startsWith(p))` becoming
//! `["./", "../", ".../"].some(...)` changes the owner's result only for an
//! input that the added element matches, and `s.replace(/&/g, "&amp;")`
//! gaining `.replace(/~/g, "&#126;")` changes it only for an input that holds
//! `~`. An exact assertion on `isRel("./a")` passes on both versions, however
//! exact the matcher is, so reach plus a strong oracle does not discriminate
//! the change. An `exposed` ladder result whose change is one such addition
//! keeps its credit only when a related strong assertion's owner call shows
//! an activating input: a literal argument holding the added text, or, when
//! an argument is not a closed literal (a table row, a variable) or the call
//! is not read, a test file that holds the added text outside its imports.
//! An added operand of a `&&` / `||` chain is the #16969 rule's, not this
//! one's.
//!
//! The rule only withdraws credit. Only a plain string element of an array
//! literal that a membership or search method reads (`some`, `includes`,
//! `find`, `indexOf` and their siblings), and a whole appended
//! `.replace(...)` / `.replaceAll(...)` call, are read as an added
//! alternative; every other edit keeps the ladder verdict. A replace pattern
//! the reader cannot turn into literal text has no readable activating input,
//! so it is never witnessed (fail closed toward `weakly_exposed`).

use super::*;

/// What one side of the change adds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AddedAlternativeKind {
    /// A string element added to an array literal that `method` searches.
    ArrayElement { method: String },
    /// A whole `.replace(...)` / `.replaceAll(...)` call appended to a chain.
    ChainedReplace { method: String },
}

/// One added input-conditional alternative and the text an input must hold
/// to activate it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AddedAlternative {
    pub(crate) kind: AddedAlternativeKind,
    /// The added text as written (`".../"`, `.replace(/~/g, "&#126;")`).
    pub(crate) added: String,
    /// Texts of which an activating input holds at least one; `None` when
    /// the pattern is not read as literal text.
    pub(crate) needles: Option<Vec<String>>,
    /// The replace pattern carries the `i` flag.
    pub(crate) case_insensitive: bool,
    /// The reading before any #17589 widening: the needles and flag an
    /// input must match when it is not the argument the widening reads.
    pub(crate) plain: (Option<Vec<String>>, bool),
    /// The bare name the searched argument or replace chain starts from.
    /// The widened reading holds only for the owner argument at that
    /// parameter's position; every other argument and the test-file
    /// fallback use [`Self::plain`].
    pub(crate) base: Option<String>,
    /// A sticky earlier replace widened activation to a whole literal
    /// equal to the pattern's single character, not a substring (#19614).
    pub(crate) sticky_literal: Option<String>,
    /// When a negative `fromIndex` shifts a forward value search onto the
    /// appended element only (#19614).
    pub(crate) from_index_shift: Option<FromIndexShift>,
    /// Whether [`Self::sticky_literal`] matches case-insensitively.
    pub(crate) sticky_case_insensitive: bool,
    /// A `(name + "text")` base can complete a longer needle across the
    /// join: a literal input ending in one of these texts activates the
    /// call (`(s + "b")` then `.replace(/ab/g, ..)` for an input ending in
    /// `a`; #20047). Named in the limitation; matching evaluates the join
    /// itself through [`Self::suffix_text`].
    pub(crate) suffix_anchors: Vec<String>,
    /// The text the suffix concat joins after the name, as written, when
    /// [`Self::suffix_anchors`] is not empty.
    pub(crate) suffix_text: Option<String>,
}

/// A forward `includes` / `indexOf` search whose negative `fromIndex` lands
/// only on the appended array element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FromIndexShift {
    pub(crate) mode: CaseMode,
    /// Element texts dropped from the old search window, already in [`CaseMode`].
    pub(crate) priors: Vec<String>,
    /// The appended element's text.
    pub(crate) added: String,
}

impl AddedAlternative {
    /// The missing-evidence line for the owner.
    pub(crate) fn limitation(&self, owner: &str) -> String {
        let what = match &self.kind {
            AddedAlternativeKind::ArrayElement { method } => format!(
                "only adds the element `{}` to the array that `.{method}(...)` searches",
                self.added
            ),
            AddedAlternativeKind::ChainedReplace { .. } => {
                format!("only appends `{}`", self.added)
            }
        };
        let activating = match &self.needles {
            Some(needles) if needles.iter().any(String::is_empty) => "for every input".to_string(),
            Some(needles) => format!(
                "only for an input holding {}{}",
                needles
                    .iter()
                    .map(|needle| format!("`{needle}`"))
                    .collect::<Vec<_>>()
                    .join(" or "),
                self.suffix_anchors
                    .iter()
                    .map(|anchor| format!(" or ending in `{anchor}`"))
                    .collect::<String>()
            ),
            None => "only for an input the added pattern matches".to_string(),
        };
        format!(
            "The change to `{owner}` {what}, which changes the result {activating}, and no related test is shown to call `{owner}` with such an input; an exact assertion on the tested inputs passes on both versions. Add a case whose input the added alternative matches."
        )
    }

    /// Whether the owner call argument at `position` activates the
    /// alternative. Only the argument bound to [`Self::base`] gets the
    /// widened reading: in `f(s, t)` an `&` in `t` never reaches
    /// `s.replace(/&/g, ";")` (#17589). A case-folded value search compares
    /// the whole argument with the element, so a literal argument must
    /// equal it in some case: `"BETA"` does not activate an added `"b"`.
    fn matches_argument(&self, argument: &str, position: usize, params: &[String]) -> bool {
        let at_base = self
            .base
            .as_ref()
            .is_some_and(|base| params.get(position) == Some(base));
        if !at_base {
            return self.matches(argument);
        }
        if let Some(shift) = &self.from_index_shift {
            return plain_string_literal(argument.trim()).is_some_and(|value| {
                let search = case_fold_input(shift.mode, &value);
                shift.priors.iter().any(|prior| {
                    shift.mode.keeps(prior) && case_fold_input(shift.mode, prior) == search
                }) && shift.added != search
            });
        }
        if self.folded_value_search() {
            let Some(needles) = &self.needles else {
                return false;
            };
            return plain_string_literal(argument.trim()).is_some_and(|value| {
                case_fold_stable(&value) && {
                    let value = value.to_lowercase();
                    needles
                        .iter()
                        .any(|needle| case_fold_stable(needle) && needle.to_lowercase() == value)
                }
            });
        }
        self.matches_widened(argument)
    }

    fn folded_value_search(&self) -> bool {
        self.case_insensitive && matches!(self.kind, AddedAlternativeKind::ArrayElement { .. })
    }

    /// The plain reading, for any text the widening does not read.
    fn matches(&self, text: &str) -> bool {
        let (needles, case_insensitive) = &self.plain;
        contains_needle(needles.as_deref(), *case_insensitive, text)
    }

    fn matches_widened(&self, text: &str) -> bool {
        let literal = plain_string_literal(text.trim());
        if let Some(sticky) = &self.sticky_literal {
            if literal.as_ref().is_some_and(|literal| {
                if self.sticky_case_insensitive {
                    literal.eq_ignore_ascii_case(sticky)
                } else {
                    literal == sticky
                }
            }) {
                return true;
            }
            let Some(needles) = &self.needles else {
                return false;
            };
            let rest: Vec<String> = needles
                .iter()
                .filter(|needle| *needle != sticky)
                .cloned()
                .collect();
            return contains_needle(Some(&rest), self.case_insensitive, text);
        }
        // Fold the joined text, not the literal alone: a case change sees
        // the whole join, so `"ΑΣ"` lowercases to `ας` on its own but to
        // `ασb` before a `"b"` (#20047 review).
        if let (Some(literal), Some(text)) = (&literal, &self.suffix_text)
            && contains_needle(
                self.needles.as_deref(),
                self.case_insensitive,
                &format!("{literal}{text}"),
            )
        {
            return true;
        }
        contains_needle(self.needles.as_deref(), self.case_insensitive, text)
    }
}

fn contains_needle(needles: Option<&[String]>, case_insensitive: bool, text: &str) -> bool {
    let Some(needles) = needles else {
        return false;
    };
    if case_insensitive {
        // The fold compares lowercase forms, which matches JavaScript only
        // for text whose case maps round-trip (#20052).
        if !case_fold_stable(text) {
            return false;
        }
        let text = text.to_lowercase();
        needles
            .iter()
            .any(|needle| case_fold_stable(needle) && text.contains(&needle.to_lowercase()))
    } else {
        needles.iter().any(|needle| text.contains(needle.as_str()))
    }
}

/// Whether comparing `text` by its lowercase form agrees with every case
/// change JavaScript may apply before the compare (`toUpperCase`,
/// `toLowerCase`, a regex `i` flag): each character's lowercase and
/// uppercase forms must map back onto each other. KELVIN SIGN `K` lowercases
/// to `k` but `toUpperCase` leaves it as itself, so `"K".toUpperCase()` never
/// holds `K`; such text is not read as matching under a fold (#20052).
/// Refusing only withholds credit.
fn case_fold_stable(text: &str) -> bool {
    text.chars().all(|ch| {
        let lower: String = ch.to_lowercase().collect();
        let upper: String = ch.to_uppercase().collect();
        lower.to_uppercase() == upper && upper.to_lowercase() == lower
    })
}

/// Array methods whose result depends on which elements match the input.
const SEARCH_METHODS: [&str; 8] = [
    "some",
    "includes",
    "find",
    "findIndex",
    "findLast",
    "findLastIndex",
    "indexOf",
    "lastIndexOf",
];

/// The [`SEARCH_METHODS`] that return a position, not a value or a boolean.
const INDEX_METHODS: [&str; 4] = ["findIndex", "findLastIndex", "indexOf", "lastIndexOf"];

/// The [`SEARCH_METHODS`] that compare each element with one argument value.
const VALUE_METHODS: [&str; 3] = ["includes", "indexOf", "lastIndexOf"];

/// Forward value searches whose `fromIndex` moves with the array length.
const FORWARD_VALUE_METHODS: [&str; 2] = ["includes", "indexOf"];

/// The alternative `new_line` adds to `old_line`, when `new_line` is
/// `old_line` with one inserted span that is a string element of a searched
/// array literal or a whole appended `.replace(...)` / `.replaceAll(...)`.
/// A removal (the reverse edit) is not read: dropping an alternative is
/// observed by any tested input that it matched, which is a different
/// witness.
pub(crate) fn ts_added_alternative(old_line: &str, new_line: &str) -> Option<AddedAlternative> {
    let (old, new) = (old_line.trim(), new_line.trim());
    let new_chars: Vec<char> = new.chars().collect();
    let old_chars: Vec<char> = old.chars().collect();
    let added_len = new_chars.len().checked_sub(old_chars.len())?;
    if added_len == 0 {
        return None;
    }
    let prefix = new_chars
        .iter()
        .zip(&old_chars)
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = new_chars
        .iter()
        .rev()
        .zip(old_chars.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let first = old_chars.len().saturating_sub(suffix);
    if first > prefix {
        return None;
    }
    let masked: Vec<char> = ts_mask_literals_and_comments(new).chars().collect();
    let old_masked: Vec<char> = ts_mask_literals_and_comments(old).chars().collect();
    if masked.len() != new_chars.len() || old_masked.len() != old_chars.len() {
        return None;
    }
    (first..=prefix).find_map(|at| {
        let end = at + added_len;
        let inserted: String = new_chars[at..end].iter().collect();
        // The insertion point is code in the old line: neither neighbor is
        // masked literal or comment text. Whole-line masks are not compared
        // position by position, because regex masking near the span can
        // differ between the two lines, and a fragment is not re-masked on
        // its own, because out of context `<>` in a regex class reads as a
        // JSX fragment (#17417 review).
        let code_at = |index: usize| old_masked.get(index) == old_chars.get(index);
        if (at > 0 && !code_at(at - 1)) || !code_at(at) {
            return None;
        }
        // Both ends of the span are code, not masked literal text.
        if masked.get(at) != new_chars.get(at)
            || masked.get(end.saturating_sub(1)) != new_chars.get(end.saturating_sub(1))
        {
            return None;
        }
        added_array_element(&new_chars, &masked, at, end, &inserted)
            .or_else(|| appended_replace(&new_chars, &masked, at, end, &inserted))
    })
}

/// `[a, b]` -> `[a, b, "c"]` (or `["c", a, b]`, or a middle position), where
/// the array literal is searched by one of [`SEARCH_METHODS`].
fn added_array_element(
    new: &[char],
    masked: &[char],
    at: usize,
    end: usize,
    inserted: &str,
) -> Option<AddedAlternative> {
    let before: String = new[..at].iter().collect();
    let after: String = new[end..].iter().collect();
    let trimmed = inserted.trim();
    let (before_end, after_start) = (before.trim_end(), after.trim_start());
    let appended_last = trimmed.starts_with(',') && after_start.starts_with(']');
    let element = if let Some(rest) = trimmed.strip_prefix(',') {
        // `, "c"` after an element, before `]` or the next `,`.
        if before_end.ends_with(['[', ',']) || !after_start.starts_with([']', ',']) {
            return None;
        }
        rest.trim()
    } else {
        // `"c", ` after `[` or a `,`, before an element.
        let rest = trimmed.strip_suffix(',')?;
        if !before_end.ends_with(['[', ',']) || after_start.starts_with([']', ',']) {
            return None;
        }
        rest.trim()
    };
    let content = plain_string_literal(element)?;
    if content.is_empty() {
        return None;
    }
    let open = enclosing_open_bracket(masked, at)?;
    if !opens_array_literal(masked, open) {
        return None;
    }
    let close = matching_close_bracket(masked, open)?;
    let tail: String = masked[close + 1..].iter().collect();
    let tail = tail.trim_start().strip_prefix('.')?.trim_start();
    let method = SEARCH_METHODS.iter().find(|method| {
        tail.strip_prefix(**method)
            .is_some_and(|rest| rest.trim_start().starts_with('('))
    })?;
    // An index-returning search shifts every later match when an element
    // goes in before the end: `["a"].indexOf(s)` is 0 for `"a"` and
    // `["z", "a"].indexOf(s)` is 1, so a test of an existing input already
    // tells the versions apart (#17417 review).
    if INDEX_METHODS.contains(method) && !appended_last {
        return None;
    }
    // A callback search activates the added element for an input holding
    // it only when the callback tests the input against the element. A
    // reversed test (`(p) => p.startsWith(s)`) can pick the added element
    // for an input that does not hold it, so an existing assertion may
    // already tell the versions apart (#17417 review).
    if !VALUE_METHODS.contains(method) {
        let arguments = tail[method.len()..].trim_start().strip_prefix('(')?;
        let close = balanced_close_offset(arguments)?;
        if !callback_tests_input_holding_element(&arguments[..close]) {
            return None;
        }
    }
    // A value search compares the element with its first argument. When
    // that argument case-folds the input (`s.toLowerCase()`), an input
    // holding the element in another case activates it, so the witness
    // compares case-insensitively (#17589). Any other argument keeps the
    // plain reading: the activating input still has to hold the element.
    let case_mode = if VALUE_METHODS.contains(method) {
        tail[method.len()..]
            .trim_start()
            .strip_prefix('(')
            .and_then(|inner| {
                balanced_call_arguments(inner)
                    .and_then(|arguments| receiver_case_mode(arguments.first()?.trim()))
            })
    } else {
        None
    };
    // A value search whose argument ends in a case change (`s.toLowerCase()`)
    // finds the element for an input holding it in any case, but only when
    // the element is already in the case the change produces: a lowered
    // argument never equals `"B"`, so no input activates it (#17589).
    let plain = (Some(vec![content.clone()]), false);
    let case_changed_value_search = case_mode.is_some();
    let mode_for_shift = case_mode.as_ref().map(|(mode, _)| *mode);
    let from_index_shift = if appended_last && case_changed_value_search {
        mode_for_shift.and_then(|mode| {
            value_search_from_index_prior_only(
                method,
                &tail[method.len()..],
                open,
                close,
                new,
                mode,
            )
        })
    } else {
        None
    };
    let (mut needles, mut case_insensitive, base) = match case_mode {
        Some((mode, base)) if !mode.keeps(&content) => (None, false, Some(base)),
        Some((_, base)) => (Some(vec![content.clone()]), true, Some(base)),
        None => (Some(vec![content.clone()]), false, None),
    };
    if from_index_shift.is_some() {
        needles = None;
        case_insensitive = false;
    }
    Some(AddedAlternative {
        kind: AddedAlternativeKind::ArrayElement {
            method: (*method).to_string(),
        },
        added: element.to_string(),
        needles,
        case_insensitive,
        plain,
        base,
        sticky_literal: None,
        from_index_shift,
        sticky_case_insensitive: false,
        suffix_anchors: Vec::new(),
        suffix_text: None,
    })
}

/// A one-parameter arrow callback whose body is `X.startsWith(p)`,
/// `X.endsWith(p)`, `X.includes(p)`, `X === p` or `p === X`, where `p` is the
/// parameter and `X` is a name or member path that does not mention it: the
/// callback is true for an element only when the input holds that element.
fn callback_tests_input_holding_element(callback: &str) -> bool {
    let Some((param, body)) = callback.split_once("=>") else {
        return false;
    };
    let param = param.trim();
    let param = param
        .strip_prefix('(')
        .and_then(|inner| inner.strip_suffix(')'))
        .unwrap_or(param);
    let param = param.split(':').next().unwrap_or("").trim();
    if !is_identifier(param) {
        return false;
    }
    let body = body.trim();
    let body = match body.strip_prefix('{') {
        Some(block) => {
            let Some(block) = block.trim_end().strip_suffix('}') else {
                return false;
            };
            let Some(returned) = block.trim().strip_prefix("return ") else {
                return false;
            };
            returned.trim().trim_end_matches(';').trim()
        }
        None => body,
    };
    let other = ["startsWith", "endsWith", "includes"]
        .iter()
        .find_map(|method| {
            body.strip_suffix(&format!(".{method}({param})"))
                .or_else(|| body.strip_suffix(&format!(".{method}( {param} )")))
        })
        .or_else(|| body.strip_suffix(&format!(" === {param}")))
        .or_else(|| body.strip_prefix(&format!("{param} === ")));
    other.is_some_and(|other| {
        // A plain name or member path: a call such as `s.toLowerCase()`
        // changes which inputs hold the element.
        let other = other.trim();
        other.split('.').all(is_identifier) && !mentions_identifier(other, param)
    })
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_' || first == '$')
        && chars.all(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$')
}

fn mentions_identifier(text: &str, name: &str) -> bool {
    text.split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$'))
        .any(|token| token == name)
}

/// `s.replace(/&/g, "&amp;")` -> `s.replace(/&/g, "&amp;").replace(/~/g,
/// "&#126;")`: the inserted span is exactly one whole replace call that
/// follows a value and is followed by the rest of the chain or the
/// statement's end.
fn appended_replace(
    new: &[char],
    masked: &[char],
    at: usize,
    end: usize,
    inserted: &str,
) -> Option<AddedAlternative> {
    let before: String = new[..at].iter().collect();
    let after: String = new[end..].iter().collect();
    let method = ["replaceAll", "replace"]
        .into_iter()
        .find(|method| inserted.starts_with(&format!(".{method}(")))?;
    let inner = &inserted[method.len() + 2..];
    let close = balanced_close_offset(inner)?;
    if close + 1 != inner.len() {
        return None;
    }
    let value_end = before.chars().last().is_some_and(|ch| {
        ch == ')' || ch == ']' || crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$'
    });
    let chain_continues =
        after.is_empty() || after.starts_with(['.', ';', ')', ',', '}', ' ', ']']);
    if !value_end || !chain_continues {
        return None;
    }
    let arguments = balanced_call_arguments(inner)?;
    let [pattern, _replacement] = arguments.as_slice() else {
        return None;
    };
    let (needles, case_insensitive) = pattern_needles(pattern.trim());
    let plain = (needles.clone(), case_insensitive);
    // An earlier step in the chain can write or recase the needle for an
    // input that does not hold it: `s.replace(/&/g, "&amp;")` writes the `;`
    // that an appended `.replace(/;/g, "")` removes (#17589). The activating
    // set is widened only where the widening is exact; anything the reader
    // cannot follow keeps the plain reading.
    // A sticky pattern matches only at its start offset, so the plain
    // reading is the most the reader can say about it.
    let (
        (needles, case_insensitive),
        base,
        sticky_literal,
        sticky_case_insensitive,
        (suffix_anchors, suffix_text),
    ) = match needles {
        Some(needles) if !sticky_regex(pattern.trim()) => {
            chain_activating_needles(new, masked, at, needles, case_insensitive)
        }
        needles => (
            (needles, case_insensitive),
            None,
            None,
            false,
            (Vec::new(), None),
        ),
    };
    Some(AddedAlternative {
        kind: AddedAlternativeKind::ChainedReplace {
            method: method.to_string(),
        },
        added: inserted.to_string(),
        needles,
        case_insensitive,
        plain,
        base,
        sticky_literal,
        from_index_shift: None,
        sticky_case_insensitive,
        suffix_text: (!suffix_anchors.is_empty())
            .then_some(suffix_text)
            .flatten(),
        suffix_anchors,
    })
}

/// The literal texts a replace pattern matches: a plain string's content,
/// a regex whose body is literal characters (escaped punctuation allowed),
/// or a regex whose body is one character class of such characters. Any
/// other pattern is `None`.
fn pattern_needles(pattern: &str) -> (Option<Vec<String>>, bool) {
    if let Some(content) = plain_string_literal(pattern) {
        return ((!content.is_empty()).then(|| vec![content]), false);
    }
    let Some(rest) = pattern.strip_prefix('/') else {
        return (None, false);
    };
    let Some(close) = rest.rfind('/') else {
        return (None, false);
    };
    let (body, flags) = (&rest[..close], &rest[close + 1..]);
    if body.is_empty()
        || !flags
            .chars()
            .all(|flag| matches!(flag, 'g' | 'i' | 'm' | 's' | 'u' | 'y' | 'd'))
    {
        return (None, false);
    }
    let case_insensitive = flags.contains('i');
    // One atom repeated with `+` (`/\d+/`, `/;+/`) matches where the atom
    // alone does, so an input activates it exactly when it holds the atom.
    let body = match body.strip_suffix('+') {
        Some(atom) if single_regex_atom(atom) => atom,
        _ => body,
    };
    if body == "\\d" {
        return (
            Some(('0'..='9').map(String::from).collect()),
            case_insensitive,
        );
    }
    if let Some(chars) = body
        .strip_prefix('(')
        .and_then(|fragment| fragment.strip_suffix(')'))
        .filter(|fragment| !fragment.contains('('))
        .and_then(|inner| literal_regex_chars(inner, false))
        .filter(|chars| !chars.is_empty())
    {
        return (Some(vec![chars.into_iter().collect()]), case_insensitive);
    }
    if let Some(class) = body.strip_prefix('[').and_then(|b| b.strip_suffix(']')) {
        let Some(chars) = literal_regex_chars(class, true) else {
            return (None, false);
        };
        if chars.is_empty() {
            return (None, false);
        }
        return (
            Some(chars.into_iter().map(String::from).collect()),
            case_insensitive,
        );
    }
    match literal_regex_chars(body, false) {
        Some(chars) if !chars.is_empty() => {
            (Some(vec![chars.into_iter().collect()]), case_insensitive)
        }
        _ => (None, false),
    }
}

/// Whether a regex fragment is one atom: `\d`, one literal or escaped
/// character, or one character class of literal characters.
fn single_regex_atom(atom: &str) -> bool {
    if atom == "\\d" {
        return true;
    }
    if let Some(class) = atom.strip_prefix('[').and_then(|b| b.strip_suffix(']')) {
        return literal_regex_chars(class, true).is_some_and(|chars| !chars.is_empty());
    }
    literal_regex_chars(atom, false).is_some_and(|chars| chars.len() == 1)
}

/// The characters of a regex fragment made only of literal characters and
/// escaped punctuation. Inside a class, `-` (a range) and a leading `^`
/// (negation) are not literal.
fn literal_regex_chars(fragment: &str, in_class: bool) -> Option<Vec<char>> {
    let mut chars = Vec::new();
    let mut iter = fragment.chars();
    while let Some(ch) = iter.next() {
        if ch == '\\' {
            let escaped = iter.next()?;
            if escaped.is_alphanumeric() {
                return None;
            }
            chars.push(escaped);
            continue;
        }
        let special = if in_class {
            matches!(ch, '-' | '^' | '[' | ']')
        } else {
            matches!(
                ch,
                '.' | '^' | '$' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
            )
        };
        if special {
            return None;
        }
        chars.push(ch);
    }
    Some(chars)
}

/// The content of a `"..."`, `'...'` or interpolation-free template literal
/// with no escape.
fn plain_string_literal(text: &str) -> Option<String> {
    let quote = text.chars().next()?;
    if !matches!(quote, '"' | '\'' | '`') || text.len() < 2 || !text.ends_with(quote) {
        return None;
    }
    let content = &text[1..text.len() - 1];
    if content.contains(['\\', quote]) || (quote == '`' && content.contains("${")) {
        return None;
    }
    Some(content.to_string())
}

/// The position of the unmatched `[` that encloses `at` in masked text.
fn enclosing_open_bracket(masked: &[char], at: usize) -> Option<usize> {
    let mut depth = 0usize;
    for index in (0..at).rev() {
        match masked[index] {
            ']' | ')' | '}' => depth += 1,
            '(' | '{' => depth = depth.checked_sub(1)?,
            '[' if depth == 0 => return Some(index),
            '[' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The `]` matching the `[` at `open` in masked text.
fn matching_close_bracket(masked: &[char], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, ch) in masked.iter().enumerate().skip(open) {
        match ch {
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (*ch == ']').then_some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether the `[` at `open` starts an array literal rather than an index
/// access: it follows an operator, opening punctuation, `return`, or the
/// start of the line.
fn opens_array_literal(masked: &[char], open: usize) -> bool {
    let before: String = masked[..open].iter().collect();
    let before = before.trim_end();
    let Some(last) = before.chars().last() else {
        return true;
    };
    if crate::analysis::is_name_letter(last) || last == '_' || last == '$' {
        let word: String = before
            .chars()
            .rev()
            .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_' || *ch == '$')
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        return matches!(word.as_str(), "return" | "yield" | "await");
    }
    !matches!(last, ')' | ']' | '}' | '"' | '\'' | '`' | '.')
}

/// Whether some related strong assertion's owner call shows an input that
/// activates the added alternative: a readable argument holding the added
/// text, or, when an argument is not a closed literal or the call's
/// arguments are not read, a test file holding the added text outside its
/// import lines. Anything else is no witness (fail closed).
pub(crate) fn ts_added_alternative_witnessed(
    alternative: &AddedAlternative,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    if alternative.needles.is_none() && alternative.from_index_shift.is_none() {
        return false;
    }
    candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .filter(|candidate| {
            !local_identifier_declared_in_test_body(&candidate.test.body_text, &owner.name)
        })
        .any(|candidate| {
            let test = candidate.test;
            let receivers =
                unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
            let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
            let mut file_text: Option<Option<String>> = None;
            test.assertions.iter().any(|assertion| {
                if assertion.oracle_strength.rank() < OracleStrength::Strong.rank() {
                    return false;
                }
                let arguments =
                    ts_observed_owner_call_arguments(test, assertion, &names, owner, &receivers)
                        .map(|arguments| {
                            substitute_constant_arguments(
                                arguments,
                                test,
                                owner,
                                alias_map,
                                workspace_root,
                            )
                        });
                if let Some(arguments) = &arguments {
                    if arguments.iter().enumerate().any(|(position, argument)| {
                        alternative.matches_argument(argument, position, &owner.params)
                    }) {
                        return true;
                    }
                    if arguments
                        .iter()
                        .all(|argument| closed_literal(argument.trim()))
                    {
                        return false;
                    }
                }
                file_text
                    .get_or_insert_with(|| test_file_code(test, workspace_root))
                    .as_deref()
                    .is_some_and(|text| alternative.matches(text))
            })
        })
}

/// A literal whose value is fixed by its text: a string with no
/// interpolation, a number, a boolean, `null`, or an array/object literal
/// with no identifier outside its string literals.
fn closed_literal(argument: &str) -> bool {
    if plain_string_literal(argument).is_some()
        || matches!(argument, "true" | "false" | "null")
        || argument.parse::<f64>().is_ok()
    {
        return true;
    }
    if argument.starts_with(['"', '\'']) {
        // An escaped string is still a fixed value.
        return argument.len() >= 2 && argument.ends_with(&argument[..1]);
    }
    false
}

/// The test file's text with its import and `require` lines removed, read
/// from the analyzed snapshot; the test body alone when it cannot be read.
fn test_file_code(test: &TypeScriptTest, workspace_root: Option<&Path>) -> Option<String> {
    let text = workspace_root
        .and_then(|root| {
            crate::analysis::committed_source::read_source_bytes(root, &test.file)
                .ok()
                .flatten()
        })
        .and_then(super::decode_source_bytes)
        .map(super::bounded_read::normalize_crlf)
        .unwrap_or_else(|| test.body_text.clone());
    Some(
        text.lines()
            .filter(|line| {
                let trimmed = line.trim_start();
                !(trimmed.starts_with("import ")
                    || (trimmed.starts_with("export ") && trimmed.contains(" from "))
                    || trimmed.contains("require("))
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// Text-preserving calls that may sit between a replace chain's base and
/// the appended replace: they only remove characters at the ends, so every
/// substring of their result is a substring of their input.
const PRESERVING_CHAIN_METHODS: [&str; 3] = ["trim", "trimStart", "trimEnd"];

/// An identifier or a dotted member path (`s`, `opts.mode`, `this.name`).
fn identifier_path(text: &str) -> bool {
    !text.is_empty() && text.split('.').all(is_identifier)
}

/// The case a case-changing call leaves a string in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaseMode {
    Lower,
    Upper,
}

impl CaseMode {
    fn of(method: &str) -> Option<Self> {
        match method {
            "toLowerCase" | "toLocaleLowerCase" => Some(Self::Lower),
            "toUpperCase" | "toLocaleUpperCase" => Some(Self::Upper),
            _ => None,
        }
    }

    /// Whether `text` is already in this case, so a changed string can hold it.
    fn keeps(self, text: &str) -> bool {
        match self {
            Self::Lower => text.to_lowercase() == text,
            Self::Upper => text.to_uppercase() == text,
        }
    }
}

/// One step of a replace chain before the appended call.
enum ChainStep {
    /// `.replace(pattern, "plain")`: the pattern's needles (`None` when
    /// unreadable), its `i` flag, and the text the replacement writes: a
    /// plain string without `$`, or the plain string an arrow function
    /// returns (`None` for any other function, a name or a `$` substitution).
    Replace {
        needles: Option<Vec<String>>,
        case_insensitive: bool,
        replacement: Option<String>,
        sticky_start: Option<char>,
    },
    /// `trim` / `trimStart` / `trimEnd`.
    Trim,
    /// A case change.
    Case(CaseMode),
    /// The chain's base joins the string `text` to the name
    /// (`(s + ";")`), so the text is in every input's result. `suffix`
    /// is set when the text follows the name.
    Concat { text: String, suffix: bool },
}

/// The activating needles of the appended replace at `at` and whether they
/// compare case-insensitively. Walks the chain back from the appended call,
/// keeping the set of texts the value must hold at each point:
/// - a trim step keeps it unless a needle holds whitespace the trim may drop;
/// - a case change keeps only needles already in its case and folds the
///   compare; a set it empties means no input activates the call;
/// - a `(name + "text")` base whose text holds a needle puts it in every
///   result, so every input activates the call (the empty needle);
/// - a replace whose pattern matches a needle may remove it, so it stops
///   the widening; one whose plain replacement holds a one-character needle
///   adds its own pattern's needles, and one whose replacement holds none
///   adds nothing.
///
/// Anything else (an unreadable base, call or pattern, a sticky pattern, a
/// non-constant function or a `$` string replacement that may write a needle, a longer needle after a replace, or
/// pattern flags that disagree on a cased needle) returns the plain reading:
/// the appended needles alone.
///
/// Also returns the name or member path the chain starts from, which the
/// widened reading is about, and the suffix anchors with the suffix concat's
/// text.
type WidenedAppendedReplace = (
    (Option<Vec<String>>, bool),
    Option<String>,
    Option<String>,
    bool,
    (Vec<String>, Option<String>),
);

/// The widened needles and flag, the sticky literal and its flag, and the
/// suffix anchors ([`AddedAlternative::suffix_anchors`]).
type StepsWidening = (
    (Option<Vec<String>>, bool),
    Option<String>,
    bool,
    Vec<String>,
);

fn chain_activating_needles(
    new: &[char],
    masked: &[char],
    at: usize,
    needles: Vec<String>,
    case_insensitive: bool,
) -> WidenedAppendedReplace {
    match chain_steps(new, masked, at) {
        Some((steps, base)) => {
            let suffix_text = match steps.last() {
                Some(ChainStep::Concat { text, suffix: true }) => Some(text.clone()),
                _ => None,
            };
            let (widened, sticky, sticky_folded, anchors) =
                widen_through_steps(steps, needles, case_insensitive);
            (
                widened,
                Some(base),
                sticky,
                sticky_folded,
                (anchors, suffix_text),
            )
        }
        None => (
            (Some(needles), case_insensitive),
            None,
            None,
            false,
            (Vec::new(), None),
        ),
    }
}

fn widen_through_steps(
    steps: Vec<ChainStep>,
    needles: Vec<String>,
    case_insensitive: bool,
) -> StepsWidening {
    let plain = (Some(needles.clone()), case_insensitive);
    let (mut targets, mut folded) = (needles, case_insensitive);
    let mut sticky_literal = None;
    let mut sticky_case_insensitive = false;
    for (index, step) in steps.iter().enumerate() {
        let older_steps = index + 1 < steps.len();
        match step {
            ChainStep::Trim => {
                // A trim can drop a whitespace needle that an earlier step wrote.
                if targets
                    .iter()
                    .any(|target| target.chars().any(char::is_whitespace))
                {
                    return (plain, None, false, Vec::new());
                }
            }
            ChainStep::Case(mode) => {
                if !folded {
                    targets.retain(|target| mode.keeps(target));
                }
                folded = true;
                if targets.is_empty() {
                    return ((None, false), None, false, Vec::new());
                }
            }
            ChainStep::Concat { text, suffix } => {
                let fold = |text: &str| {
                    if folded {
                        text.to_lowercase()
                    } else {
                        text.to_string()
                    }
                };
                let text = fold(text);
                if targets.iter().any(|target| text.contains(&fold(target))) {
                    // Every input's result holds a needle: any input activates.
                    return ((Some(vec![String::new()]), false), None, false, Vec::new());
                }
                if targets.iter().any(|target| target.chars().count() > 1) {
                    if !suffix {
                        // The joined text can complete a longer needle.
                        return (plain, None, false, Vec::new());
                    }
                    // #20047: `name + text` is the walk's oldest step, and every
                    // newer step kept the targets exact (trims, case changes,
                    // and replaces that only ever wrote one-character
                    // needles). So the result holds a target exactly when the
                    // input does, or when the input ends in the target's head
                    // and `text` starts with the rest. Those heads are the
                    // suffix anchors; a literal input is matched by evaluating
                    // the join itself.
                    let mut anchors: Vec<String> = Vec::new();
                    for target in &targets {
                        let target = fold(target);
                        let chars: Vec<char> = target.chars().collect();
                        for split in 1..chars.len() {
                            let tail: String = chars[split..].iter().collect();
                            let head: String = chars[..split].iter().collect();
                            if text.starts_with(&tail) && !anchors.contains(&head) {
                                anchors.push(head);
                            }
                        }
                    }
                    return ((Some(targets), folded), None, false, anchors);
                }
            }
            ChainStep::Replace {
                needles: pattern,
                case_insensitive: pattern_folded,
                replacement,
                sticky_start,
            } => {
                let Some(replacement) = replacement.as_ref() else {
                    return (plain, None, false, Vec::new());
                };
                if let Some(start_char) = sticky_start {
                    if older_steps
                        || targets.iter().any(|target| target.chars().count() > 1)
                        || *pattern_folded != folded
                    {
                        return (plain, None, false, Vec::new());
                    }
                    let replacement = if folded {
                        replacement.to_lowercase()
                    } else {
                        replacement.clone()
                    };
                    let writes = targets.iter().any(|target| {
                        if folded {
                            let folded_target = target.to_lowercase();
                            replacement.contains(&folded_target)
                        } else {
                            replacement.contains(target.as_str())
                        }
                    });
                    if !writes {
                        return (plain, None, false, Vec::new());
                    }
                    sticky_literal = Some(start_char.to_string());
                    sticky_case_insensitive = *pattern_folded;
                    return (
                        (Some(targets), folded),
                        sticky_literal,
                        sticky_case_insensitive,
                        Vec::new(),
                    );
                }
                let Some(pattern) = pattern else {
                    return (plain, None, false, Vec::new());
                };
                let fold = |text: &str| {
                    if folded {
                        text.to_lowercase()
                    } else {
                        text.to_string()
                    }
                };
                let replacement = fold(replacement);
                // #19614: an empty replacement deletes its pattern, so it can
                // join the two sides of a longer needle: an input carrying
                // `a-b` holds `ab` after `s.replace(/-/g, "")`. Credit the
                // exact preimages (the deleted character inserted at each
                // internal boundary) only for the narrow shape that is sound:
                // one literal single-character pattern, no older replace or
                // concat that could rewrite the joined text again, and case
                // flags that agree on any cased text, as below.
                if replacement.is_empty() && pattern.len() == 1 {
                    let deleted = fold(&pattern[0]);
                    let cased = |texts: &[String]| {
                        texts
                            .iter()
                            .any(|text| text.to_lowercase() != text.to_uppercase())
                    };
                    if deleted.chars().count() == 1
                        && !steps[index + 1..].iter().any(|older| {
                            matches!(older, ChainStep::Replace { .. } | ChainStep::Concat { .. })
                        })
                        && !(*pattern_folded != folded
                            && (cased(std::slice::from_ref(&deleted)) || cased(&targets)))
                    {
                        let mut widened = targets.clone();
                        for target in &targets {
                            let chars: Vec<char> = target.chars().collect();
                            for boundary in 1..chars.len() {
                                let mut preimage: String = chars[..boundary].iter().collect();
                                preimage.push_str(&deleted);
                                preimage.extend(&chars[boundary..]);
                                if !widened.contains(&preimage) {
                                    widened.push(preimage);
                                }
                            }
                        }
                        targets = widened;
                        continue;
                    }
                }
                let writes = targets
                    .iter()
                    .any(|target| replacement.contains(&fold(target)));
                if targets.iter().any(|target| target.chars().count() > 1) {
                    // A replace can join or split a longer needle.
                    return (plain, None, false, Vec::new());
                }
                // A step whose pattern matches a needle can remove the text an
                // earlier step wrote (`.replaceAll(";", "")`), so an input
                // credited through that earlier step might never reach the
                // appended call holding it.
                let removes = pattern.iter().any(|needle| {
                    targets.iter().any(|target| {
                        if *pattern_folded || folded {
                            needle.to_lowercase().contains(&target.to_lowercase())
                        } else {
                            needle.contains(target.as_str())
                        }
                    })
                });
                if removes {
                    return (plain, None, false, Vec::new());
                }
                if !writes {
                    continue;
                }
                // One flag covers the whole set, so a cased needle may not
                // borrow the other side's flag.
                let cased = |texts: &[String]| {
                    texts
                        .iter()
                        .any(|text| text.to_lowercase() != text.to_uppercase())
                };
                if cased(pattern) && *pattern_folded != folded {
                    if folded || cased(&targets) {
                        return (plain, None, false, Vec::new());
                    }
                    folded = true;
                }
                for needle in pattern {
                    if !targets.contains(needle) {
                        targets.push(needle.clone());
                    }
                }
            }
        }
    }
    (
        (Some(targets), folded),
        sticky_literal,
        sticky_case_insensitive,
        Vec::new(),
    )
}

/// The steps of the chain before the appended replace at `at`, nearest
/// first, when the chain starts at a name or member path and every step is
/// a replace, a trim or a case change with no arguments.
fn chain_steps(new: &[char], masked: &[char], at: usize) -> Option<(Vec<ChainStep>, String)> {
    let mut steps = Vec::new();
    let mut index = at;
    loop {
        let end = trim_end_index(masked, index);
        if end == 0 {
            return None;
        }
        if masked[end - 1] != ')' {
            // The chain's base: a whole name or member path.
            let start = masked[..end]
                .iter()
                .rposition(|ch| {
                    !(crate::analysis::is_name_letter(ch) || *ch == '_' || *ch == '$' || *ch == '.')
                })
                .map_or(0, |position| position + 1);
            let base: String = new[start..end].iter().collect();
            let preceding = trim_end_index(masked, start);
            let whole = preceding == 0 || !matches!(masked[preceding - 1], ')' | ']' | '.' | '}');
            return (identifier_path(&base) && whole).then_some((steps, base));
        }
        let open = matching_open(masked, end - 1)?;
        let name_end = trim_end_index(masked, open);
        let name_start = masked[..name_end]
            .iter()
            .rposition(|ch| !(crate::analysis::is_name_letter(ch) || *ch == '_' || *ch == '$'))
            .map_or(0, |position| position + 1);
        let name: String = masked[name_start..name_end].iter().collect();
        if name.is_empty() || name == "return" {
            // A parenthesized `name + "text"` or `"text" + name` base, not
            // a call's argument list.
            let preceding = trim_end_index(masked, name_start);
            let whole = preceding == 0
                || !matches!(masked[preceding - 1], ')' | ']' | '.' | '}' | '?' | '!');
            let (base, literal, suffix) = whole
                .then(|| literal_concat(&new[open + 1..end - 1], &masked[open + 1..end - 1]))??;
            steps.push(ChainStep::Concat {
                text: literal,
                suffix,
            });
            return Some((steps, base));
        }
        let dot = trim_end_index(masked, name_start);
        if dot == 0 || masked[dot - 1] != '.' {
            return None;
        }
        let no_arguments = new[open + 1..end - 1].iter().all(|ch| ch.is_whitespace());
        if name == "replace" || name == "replaceAll" {
            let inner: String = new[open + 1..end].iter().collect();
            let arguments = balanced_call_arguments(&inner)?;
            let [pattern, replacement] = arguments.as_slice() else {
                return None;
            };
            let pattern_trim = pattern.trim();
            let is_sticky = sticky_regex(pattern_trim);
            let (pattern_needles, case_insensitive) = pattern_needles(pattern_trim);
            let sticky_start = is_sticky
                .then(|| {
                    pattern_needles.as_ref().and_then(|needles| {
                        needles
                            .first()
                            .filter(|needle| needle.chars().count() == 1)
                            .and_then(|needle| needle.chars().next())
                    })
                })
                .flatten();
            let needles = pattern_needles.filter(|_| !is_sticky);
            steps.push(ChainStep::Replace {
                needles,
                case_insensitive,
                replacement: readable_replace_replacement(pattern_trim, replacement.trim())
                    .or_else(|| constant_arrow_replacement(replacement.trim())),
                sticky_start,
            });
        } else if let Some(mode) = CaseMode::of(&name).filter(|_| no_arguments) {
            steps.push(ChainStep::Case(mode));
        } else if PRESERVING_CHAIN_METHODS.contains(&name.as_str()) && no_arguments {
            steps.push(ChainStep::Trim);
        } else {
            return None;
        }
        index = dot - 1;
    }
}

/// The name or member path and the string a `name + "text"` or
/// `"text" + name` concatenation joins, and whether the string follows the
/// name, when the expression is exactly that (one `+` outside string
/// literals, a plain string with no escape on one side and a whole name or
/// member path on the other).
fn literal_concat(inner: &[char], inner_masked: &[char]) -> Option<(String, String, bool)> {
    // `new` and `masked` align by character, not by byte: the split point
    // is a character index read from the masked text.
    let mut plus = inner_masked
        .iter()
        .enumerate()
        .filter(|(_, ch)| **ch == '+');
    let (at, _) = plus.next()?;
    if plus.next().is_some() {
        return None;
    }
    let left: String = inner[..at].iter().collect();
    let right: String = inner[at + 1..].iter().collect();
    let pair = |name: &str, literal: &str, suffix: bool| {
        let literal = plain_string_literal(literal)?;
        identifier_path(name).then(|| (name.to_string(), literal, suffix))
    };
    let (left, right) = (left.trim(), right.trim());
    pair(left, right, true).or_else(|| pair(right, left, false))
}

/// The string an arrow-function replacement always returns: `() => ";"` or
/// `(m) => ";"` with a plain string body. A function's return value is used
/// as written, so a `$` in it is literal text.
fn constant_arrow_replacement(replacement: &str) -> Option<String> {
    let (parameters, body) = replacement.split_once("=>")?;
    let parameters = parameters.trim();
    let list = parameters
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or(parameters);
    let simple = list
        .split(',')
        .map(str::trim)
        .all(|name| name.is_empty() || is_identifier(name));
    if !simple {
        return None;
    }
    plain_string_literal(body.trim())
}

/// Prior array element strings when a negative `fromIndex` shifts the
/// search onto the appended element only.
fn case_fold_input(mode: CaseMode, value: &str) -> String {
    match mode {
        CaseMode::Lower => value.to_lowercase(),
        CaseMode::Upper => value.to_uppercase(),
    }
}

fn value_search_from_index_prior_only(
    method: &str,
    call_tail: &str,
    open: usize,
    close: usize,
    new: &[char],
    mode: CaseMode,
) -> Option<FromIndexShift> {
    if !FORWARD_VALUE_METHODS.contains(&method) {
        return None;
    }
    let inner = call_tail.trim_start().strip_prefix('(')?;
    let arguments = balanced_call_arguments(inner)?;
    let from_index = arguments.get(1)?.trim().parse::<i64>().ok()?;
    if from_index >= 0 {
        return None;
    }
    let elements = array_string_literal_elements(new, open, close)?;
    if elements.len() < 2 {
        return None;
    }
    let new_len = elements.len();
    let added_index = new_len - 1;
    let start = usize::try_from((new_len as i64 + from_index).max(0)).ok()?;
    if start != added_index {
        return None;
    }
    let old_start = usize::try_from((added_index as i64 + from_index).max(0)).ok()?;
    if old_start >= start {
        return None;
    }
    let priors = elements[old_start..start].to_vec();
    if priors.is_empty() {
        return None;
    }
    Some(FromIndexShift {
        mode,
        priors,
        added: elements[added_index].clone(),
    })
}

/// String-literal elements of the `[` at `open` through `close`.
fn array_string_literal_elements(new: &[char], open: usize, close: usize) -> Option<Vec<String>> {
    let text: String = new[open..=close].iter().collect();
    let inner = text.strip_prefix('[')?.strip_suffix(']')?;
    let mut elements = Vec::new();
    let mut rest = inner.trim();
    while !rest.is_empty() {
        let trimmed = rest.trim_start();
        let quote = trimmed.chars().next()?;
        if !matches!(quote, '"' | '\'' | '`') {
            return None;
        }
        let content_start = trimmed
            .char_indices()
            .nth(1)
            .map(|(index, _)| index)
            .unwrap_or(trimmed.len());
        let close_quote = trimmed[content_start..].find(quote)? + content_start;
        let literal = &trimmed[..=close_quote];
        elements.push(plain_string_literal(literal)?);
        rest = trimmed[close_quote + 1..].trim_start();
        if let Some(after) = rest.strip_prefix(',') {
            rest = after;
        }
    }
    (!elements.is_empty()).then_some(elements)
}

/// The replacement text of a replace call when the pattern is a readable
/// literal regex and the replacement is a plain string whose only `$` forms
/// are `$&` or `$1`..`$9` for a single literal capture (#19614).
fn readable_replace_replacement(pattern: &str, replacement: &str) -> Option<String> {
    let replacement = plain_string_literal(replacement)?;
    if !replacement.contains('$') {
        return Some(replacement);
    }
    let (matched, group) = pattern_single_literal_match(pattern)?;
    let mut out = String::new();
    let mut chars = replacement.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '$' {
            out.push(ch);
            continue;
        }
        let next = chars.next()?;
        if next == '&' {
            out.push_str(&matched);
            continue;
        }
        if next.is_ascii_digit() {
            if next != '1' || group.as_deref() != Some(matched.as_str()) {
                return None;
            }
            out.push_str(&matched);
            continue;
        }
        return None;
    }
    Some(out)
}

/// The literal text one successful match of a readable regex pattern would
/// be, and the first capture when the body is `(literal)`.
fn pattern_single_literal_match(pattern: &str) -> Option<(String, Option<String>)> {
    let rest = pattern.strip_prefix('/')?;
    let close = rest.rfind('/')?;
    let (body, flags) = (&rest[..close], &rest[close + 1..]);
    if !flags
        .chars()
        .all(|flag| matches!(flag, 'g' | 'i' | 'm' | 's' | 'u' | 'y' | 'd'))
    {
        return None;
    }
    if let Some(inner) = body
        .strip_prefix('(')
        .and_then(|b| b.strip_suffix(')'))
        .filter(|inner| !inner.contains('('))
    {
        let matched = literal_regex_chars(inner, false)?;
        if matched.len() == 1 {
            let text: String = matched.iter().collect();
            return Some((text.clone(), Some(text)));
        }
        if matched.is_empty() {
            return None;
        }
        let text: String = matched.into_iter().collect();
        return Some((text.clone(), Some(text)));
    }
    let matched = literal_regex_chars(body, false)?;
    if matched.is_empty() {
        return None;
    }
    Some((matched.into_iter().collect(), None))
}

/// Whether a replace pattern is a regex literal with the sticky `y` flag.
fn sticky_regex(pattern: &str) -> bool {
    pattern
        .strip_prefix('/')
        .and_then(|rest| rest.rfind('/').map(|close| &rest[close + 1..]))
        .is_some_and(|flags| flags.contains('y'))
}

/// The case a name or member path followed only by
/// [`PRESERVING_CHAIN_METHODS`] and case-changing calls leaves its value in:
/// the last case change applied (`s.trim().toLowerCase()` is lower). `None`
/// for any other expression or a chain without a case change. Also returns
/// the name or member path the chain starts from.
fn receiver_case_mode(expression: &str) -> Option<(CaseMode, String)> {
    let mut rest = expression.trim();
    let mut mode = None;
    while let Some(stripped) = rest.strip_suffix("()") {
        let (receiver, method) = stripped.rsplit_once('.')?;
        if let Some(changed) = CaseMode::of(method.trim()) {
            // Stripping from the outside in, the first change met is the last applied.
            mode = mode.or(Some(changed));
        } else if !PRESERVING_CHAIN_METHODS.contains(&method.trim()) {
            return None;
        }
        rest = receiver.trim_end();
    }
    let mode = mode?;
    identifier_path(rest).then(|| (mode, rest.to_string()))
}

fn trim_end_index(chars: &[char], mut end: usize) -> usize {
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    end
}

/// The `(` that opens the `)` at `close` in masked text.
fn matching_open(masked: &[char], close: usize) -> Option<usize> {
    let mut depth = 0usize;
    for index in (0..=close).rev() {
        match masked[index] {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (masked[index] == '(').then_some(index);
                }
            }
            _ => {}
        }
    }
    None
}
