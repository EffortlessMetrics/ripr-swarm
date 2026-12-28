//! #5334: the value of a changed `from_str` arm, decided by evaluation.
//!
//! `assert_eq!("byte".parse::<Unit>().unwrap(), Unit::Byte)` pins the arm
//! `_ if s.eq_ignore_ascii_case("byte") => Ok(Self::Byte)`, but it names
//! neither `from_str` nor the arm. This module reads `from_str` for the test's
//! literal three times: as it is, with only the finding's arm put back, and as
//! it was before the whole diff. The arm is noticed when an exact assertion can
//! hold with the first and is known to fail with the other two.
//!
//! Closed form: the owner is the `from_str` of the standard `FromStr` for a
//! workspace type without parameters, and what decides the result is `match`,
//! `if`, early `return` and the inherent `&str` methods that [`text_method`]
//! lists. Anything else gives no answer, and the finding keeps its ordinary
//! reading.

use super::arm_value_flow::{
    may_have_bound_the_call, old_file_rebinds_std_names, std_names_are_rebound,
};
use super::display_text_flow::names::{
    Builds, Declared, Module, ModuleKey, Names, Namespace, Target, plain, segments, type_path,
};
use super::display_text_flow::raised::{asking_module, implementing_type};
use super::display_text_flow::{
    TestBody, bare_name, impl_of_owner, parse_expression, plain_test_attribute,
};
use super::gap_admission::is_ignored;
use super::owner_pin::{OwnerPinSyntax, whole_word_offsets};
use super::reveal::assertion_comparison_operands;
use crate::analysis::diff::{
    BaseOwner, ChangedFile, ChangedLine, ModuleDeclarations, OldSources, verified_base_owner,
};
use crate::analysis::facts::{FunctionContainer, FunctionSummary, OracleFact, TestSummary};
use crate::analysis::rust_index::{RustIndex, find_file_facts};
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::{OracleKind, OracleStrength, Probe, ProbeFamily};
use ra_ap_syntax::ast::{HasArgList, HasAttrs, HasGenericParams, HasName};
use ra_ap_syntax::{AstNode, AstToken, SyntaxNode, ast};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::rc::Rc;

const MAX_OWNER_BYTES: usize = 32_768;

/// The assertion that notices the changed arm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct FromStrFlow {
    pub test: String,
    pub file: std::path::PathBuf,
    pub line: usize,
    pub assertion: String,
    /// The type that `from_str` builds.
    pub type_name: String,
    /// The text the test parses.
    pub input: String,
}

/// The tests that notice the arm of `probe`, with the first one's assertion.
pub(in crate::analysis) fn evaluate_from_str_flow<'a>(
    probe: &Probe,
    owner: &FunctionSummary,
    changed: &ChangedFile,
    index: &'a RustIndex,
    syntax: &OwnerPinSyntax,
    modules: &ModuleDeclarations,
    workspace_complete: bool,
) -> Option<(FromStrFlow, Vec<&'a TestSummary>)> {
    if !workspace_complete
        || owner.name != "from_str"
        || probe.owner.as_ref() != Some(&owner.id)
        || owner.body.len() > MAX_OWNER_BYTES
        || !changed
            .added_lines
            .iter()
            .any(|added| added.line == probe.location.line)
        || !matches!(
            probe.family,
            ProbeFamily::MatchArm
                | ProbeFamily::ReturnValue
                | ProbeFamily::ErrorPath
                | ProbeFamily::Predicate
        )
    {
        return None;
    }
    let facts = find_file_facts(index, &owner.file)?;
    if facts.used_lexical_fallback {
        return None;
    }
    let base = verified_base_owner(
        &facts.source,
        &owner.file,
        changed,
        modules,
        &owner.name,
        owner.start_line,
        owner.end_line,
    )?;
    // The trait fixes the signature: the parameter is the primitive `&str`.
    let source = parse_clean_source_file(&facts.source)?;
    let (type_name, item) = impl_of_owner(&source.tree(), owner, &facts.source)?;
    if changed
        .removed_lines
        .iter()
        .any(|removed| may_have_bound_the_call(&removed.text, &owner.name))
        || equality_is_new(changed, &type_name)
    {
        return None;
    }
    let new = Body::read(&base.new_text, &type_name)?;
    let line = probe.location.line.checked_sub(base.new_first_line)?;
    let arm = new.arm_on(line)?;
    let header = new.is_header(&arm, line);
    // A value on the header's line is the value's finding.
    let asks_selection = matches!(probe.family, ProbeFamily::MatchArm | ProbeFamily::Predicate);
    // Two on one line would leave open which of them the finding asks about.
    if asks_selection
        && (!header
            || new
                .arms()
                .filter(|(arm, _)| new.is_header(arm, line))
                .count()
                > 1)
    {
        return None;
    }
    let olds = [
        Body::read(
            &new.with_arm_put_back(&arm, line, base.new_first_line, changed)?,
            &type_name,
        )?,
        Body::read(&base.old_text, &type_name)?,
    ];

    let keys = new.keys(&arm);
    let may_reach = new.literal_that_a_test_spells(&arm, &keys);
    // The checks after this one read the whole workspace.
    let mut builds = Builds::default();
    let old_sources = modules.old_sources()?;
    let mut before = Before {
        builds: Builds::before(old_sources),
        file: &owner.file,
        lines: base.old_first_line..=base.old_first_line + base.old_text.matches('\n').count(),
        same: BTreeMap::new(),
    };
    let rivals = OnceCell::new();
    let mut admitted = None;
    let mut noticed: Vec<Input> = Vec::new();
    let mut found: Option<FromStrFlow> = None;
    let mut tests = Vec::new();
    for test in index.tests() {
        if !(test.body.contains("parse") || test.body.contains("from_str"))
            || test.generated.is_some()
            || is_ignored(test)
            || !test.attrs.iter().all(|attr| plain_test_attribute(attr))
        {
            continue;
        }
        if !may_reach(&test.body) {
            continue;
        }
        let key = (
            (owner.file.clone(), owner.start_line),
            (test.file.clone(), test.start_line),
        );
        let Some(pins) = syntax.pins_of_from_str(key, || {
            read_pins(test, &new, |pin| {
                let mut expects =
                    pin.expects(test, &item, index, &mut builds, &mut before, &rivals)?;
                expects
                    .variants
                    .retain(|name| !was_another_item(name, changed));
                Some(expects)
            })
        }) else {
            continue;
        };
        let mut noticing = None;
        let mut inputs = Vec::new();
        for pin in pins.iter() {
            let Some((_, selected)) = pin.now.taken.iter().find(|(taken, _)| *taken == arm) else {
                continue;
            };
            let Some(oracle) = test.assertions.get(pin.assertion) else {
                continue;
            };
            let fails_with = |old: &Body| {
                old.run(&pin.input)
                    .is_some_and(|run| pin.expects.holds_for(&run.value) == Some(false))
            };
            if olds.iter().all(fails_with)
                && syntax.admits_tier_return_assertion(test, oracle, index)
            {
                inputs.push(Input {
                    text: pin.input.clone(),
                    selected: selected.clone(),
                });
                noticing.get_or_insert((oracle, pin.input.clone()));
            }
        }
        let Some((oracle, input)) = noticing else {
            continue;
        };
        if !*admitted.get_or_insert_with(|| {
            !syntax.std_names_rebound(|| std_names_are_rebound(index))
                && !old_file_rebinds_std_names(changed, index)
                && !patterns_may_name_constants(&base, changed, index)
                && !a_trait_may_answer(&[&new, &olds[0], &olds[1]], old_sources, index)
        }) {
            return None;
        }
        noticed.append(&mut inputs);
        tests.push(test);
        found.get_or_insert_with(|| FromStrFlow {
            test: test.name.clone(),
            file: test.file.clone(),
            line: test.start_line,
            assertion: oracle.text.clone(),
            type_name: type_name.clone(),
            input,
        });
    }
    // Every text that the arm newly takes needs a test of its own.
    if asks_selection
        && keys.iter().any(|key| {
            let changes = |text: &str| {
                let now = new.run(text)?.value;
                Some(
                    olds.iter()
                        .map(|old| Some(old.run(text)?.value.differs(&now) != Some(false)))
                        .collect::<Option<Vec<_>>>()?
                        .into_iter()
                        .any(|changes| changes),
                )
            };
            key.spellings()
                .iter()
                .any(|text| changes(text) != Some(false))
                && !noticed.iter().any(|input| key.is_met_by(input))
        })
    {
        return None;
    }
    Some((found?, tests))
}

/// Whether a name that a pattern of either version binds may be a constant
/// that the pattern compares with: a file of the workspace declares one of that
/// name, imports something under it or has a macro that may declare one, or a
/// line that this diff removes did, or imported or passed the name to a macro.
fn patterns_may_name_constants(base: &BaseOwner, changed: &ChangedFile, index: &RustIndex) -> bool {
    let bound: BTreeSet<String> = [&base.new_text, &base.old_text]
        .into_iter()
        .filter_map(|item| parse_clean_source_file(&format!("impl T {{ {item}\n}}")))
        .flat_map(|parse| {
            parse
                .tree()
                .syntax()
                .descendants()
                .filter_map(ast::IdentPat::cast)
                .filter_map(|pattern| Some(plain(pattern.name()?.text())))
                .collect::<Vec<_>>()
        })
        .collect();
    let follows = |source: &str, word: &str| {
        whole_word_offsets(source, word).into_iter().any(|at| {
            // `*const name` is a type, `const $name` stands for any name.
            let name = source[at + word.len()..].trim_start();
            let name = name.strip_prefix("r#").unwrap_or(name);
            let end = name
                .find(|c: char| !c.is_alphanumeric() && c != '_')
                .unwrap_or(name.len());
            !source[..at].ends_with('*') && (name.starts_with('$') || bound.contains(&name[..end]))
        })
    };
    let declares = |source: &str| follows(source, "const") || follows(source, "as");
    let owner_lines =
        base.old_first_line..base.old_first_line + base.old_text.matches('\n').count() + 1;
    let imported = |line: &ChangedLine| {
        let text = line.text.as_str();
        let in_a_list = text
            .chars()
            .all(|c| c.is_alphanumeric() || c.is_whitespace() || "_,:{};#".contains(c));
        !owner_lines.contains(&line.line)
            && (in_a_list || text.contains("use ") || text.contains('!'))
            && bound
                .iter()
                .any(|name| !whole_word_offsets(text, name).is_empty())
    };
    !bound.is_empty()
        && (index.files().values().any(|facts| declares(&facts.source))
            || changed
                .removed_lines
                .iter()
                .any(|line| declares(&line.text) || imported(line)))
}

/// A text a test parses that notices the arm.
struct Input {
    text: String,
    /// What the arm's `match` compared it as.
    selected: Option<String>,
}

/// A string literal that an arm's pattern or guard compares the text to.
struct Key {
    text: String,
    ignores_case: bool,
}

impl Key {
    /// The text, and other cases of it when the comparison ignores case: an
    /// earlier arm may take one spelling only.
    fn spellings(&self) -> Vec<String> {
        let mut spellings = vec![self.text.clone()];
        if self.ignores_case {
            let (lower, upper) = (
                self.text.to_ascii_lowercase(),
                self.text.to_ascii_uppercase(),
            );
            // `Byte`, for a text that starts with a letter.
            let capital = upper.chars().take(1).chain(lower.chars().skip(1)).collect();
            spellings.extend([lower, upper, capital]);
        }
        spellings
    }

    fn is_met_by(&self, input: &Input) -> bool {
        std::iter::once(&input.text)
            .chain(&input.selected)
            .any(|text| {
                *text == self.text || (self.ignores_case && text.eq_ignore_ascii_case(&self.text))
            })
    }
}

/// What `from_str` returns, as far as it is read.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    Unit,
    Bool(bool),
    Int(u128),
    Text(String),
    /// `Ok(..)` or `Err(..)`.
    Outcome(bool, Box<Value>),
    /// `T::Variant`, `T::Variant(..)` or `T(..)` of the parsed type; the name is
    /// empty for a struct.
    Built(String, Vec<Value>),
    /// Some value of its place, which this module does not read.
    Unread,
}

impl Value {
    /// `None` when the two may be equal and may differ.
    fn differs(&self, other: &Self) -> Option<bool> {
        match (self, other) {
            (Self::Unread, _) | (_, Self::Unread) => None,
            (Self::Outcome(left, _), Self::Outcome(right, _)) if left != right => Some(true),
            (Self::Outcome(_, left), Self::Outcome(_, right)) => left.differs(right),
            (Self::Built(left, _), Self::Built(right, _)) if left != right => Some(true),
            (Self::Built(_, left), Self::Built(_, right)) => {
                if left.len() != right.len() {
                    return None;
                }
                let fields: Vec<_> = left.iter().zip(right).map(|(a, b)| a.differs(b)).collect();
                if fields.contains(&Some(true)) {
                    Some(true)
                } else {
                    fields.iter().all(Option::is_some).then_some(false)
                }
            }
            _ => Some(self != other),
        }
    }
}

/// The value of an expression, or why there is none.
enum Stop {
    Return(Value),
    Unknown,
}

type Read = Result<Value, Stop>;

#[derive(Clone, Debug)]
struct Run {
    value: Value,
    taken: Vec<Taken>,
}

/// An arm that ran, and the text its `match` selected by.
type Taken = (Arm, Option<String>);

/// One `match` arm, or one `if` without its `else`, as its place in the
/// function's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Arm {
    start: usize,
    end: usize,
    /// Where its value starts.
    value: usize,
}

/// One version of the function.
struct Body {
    text: String,
    function: ast::Fn,
    parameter: String,
    type_name: String,
}

/// The text before the function's own.
const WRAP: &str = "impl T { ";

impl Body {
    fn read(item: &str, type_name: &str) -> Option<Self> {
        let text = format!("{WRAP}{item}\n}}");
        let parse = parse_clean_source_file(&text)?;
        let mut functions = parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast);
        let (Some(function), None) = (functions.next(), functions.next()) else {
            return None;
        };
        if function.generic_param_list().is_some()
            || function
                .body()?
                .syntax()
                .descendants()
                .any(|node| ast::Attr::can_cast(node.kind()))
        {
            return None;
        }
        let mut parameters = function.param_list()?.params();
        let (Some(parameter), None) = (parameters.next(), parameters.next()) else {
            return None;
        };
        let ast::Pat::IdentPat(name) = parameter.pat()? else {
            return None;
        };
        let ast::Type::RefType(ty) = parameter.ty()? else {
            return None;
        };
        // A `mut` parameter may be another text by the time it is compared.
        if ty.ty()?.syntax().text() != "str"
            || name.pat().is_some()
            || name.ref_token().is_some()
            || name.mut_token().is_some()
        {
            return None;
        }
        Some(Self {
            parameter: plain(name.name()?.text()),
            function,
            type_name: type_name.to_string(),
            text,
        })
    }

    /// Every arm, with its pattern and guard or its condition.
    fn arms(&self) -> impl Iterator<Item = (Arm, Vec<SyntaxNode>)> {
        self.function.syntax().descendants().filter_map(|node| {
            if let Some(arm) = ast::MatchArm::cast(node.clone()) {
                let selectors = [
                    arm.pat().map(|pattern| pattern.syntax().clone()),
                    arm.guard().map(|guard| guard.syntax().clone()),
                ];
                return Some((Arm::of(&arm)?, selectors.into_iter().flatten().collect()));
            }
            let branch = ast::IfExpr::cast(node)?;
            Some((
                Arm::of_branch(&branch)?,
                vec![branch.condition()?.syntax().clone()],
            ))
        })
    }

    /// A check that a test's text spells one of `keys`, in any case, as a test
    /// that takes the arm must. It holds for every text when the arm may take
    /// texts without them.
    fn literal_that_a_test_spells(&self, arm: &Arm, keys: &[Key]) -> impl Fn(&str) -> bool {
        let text = self.text.get(arm.start..arm.value).unwrap_or("");
        let plain = |key: &Key| {
            !key.text.is_empty()
                && key
                    .text
                    .bytes()
                    .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'"' | b'\\'))
        };
        let all: Option<Vec<String>> = (!keys.is_empty()
            && keys.iter().all(plain)
            && self.only_literals_take(arm)
            && !text.contains('!'))
        .then(|| {
            keys.iter()
                .map(|key| key.text.to_ascii_lowercase())
                .collect()
        });
        move |body| {
            all.as_ref().is_none_or(|all| {
                // An escape spells a letter in another way.
                let body = body.to_ascii_lowercase();
                body.contains('\\') || all.iter().any(|key| body.contains(key))
            })
        }
    }

    /// Whether every alternative that takes the arm compares with a literal.
    fn only_literals_take(&self, arm: &Arm) -> bool {
        self.arms()
            .find(|(own, _)| own == arm)
            .is_some_and(|(_, selectors)| {
                let literals = |node: &SyntaxNode| {
                    node.descendants_with_tokens()
                        .filter_map(|element| element.into_token())
                        .filter(|token| ast::String::can_cast(token.kind()))
                        .count()
                };
                let alternatives = |node: &SyntaxNode| {
                    1 + node
                        .descendants_with_tokens()
                        .filter_map(|element| element.into_token())
                        .filter(|token| matches!(token.text(), "|" | "||"))
                        .count()
                };
                selectors
                    .iter()
                    .any(|node| literals(node) >= alternatives(node))
            })
    }

    fn line_of(&self, offset: usize) -> usize {
        self.text
            .get(..offset)
            .map_or(0, |before| before.matches('\n').count())
    }

    /// The innermost arm on `line`, counted from the function's first. No other
    /// arm may share the line.
    fn arm_on(&self, line: usize) -> Option<Arm> {
        let on_line: Vec<Arm> = self
            .arms()
            .map(|(arm, _)| arm)
            .filter(|arm| (self.line_of(arm.start)..=self.line_of(arm.end)).contains(&line))
            .collect();
        let inner = *on_line
            .iter()
            .min_by_key(|arm| (!self.is_header(arm, line), arm.end - arm.start))?;
        // The line `} else if .. {` ends one arm and starts another.
        on_line
            .iter()
            .all(|arm| {
                arm.start <= inner.start && inner.end <= arm.end
                    || arm.end <= inner.start && self.line_of(arm.start) < line
            })
            .then_some(inner)
    }

    fn is_header(&self, arm: &Arm, line: usize) -> bool {
        (self.line_of(arm.start)..=self.line_of(arm.value)).contains(&line)
    }

    /// The function with the arm as it was: the one line it replaced, or no arm
    /// when the diff added every line of it.
    fn with_arm_put_back(
        &self,
        arm: &Arm,
        line: usize,
        first_line: usize,
        changed: &ChangedFile,
    ) -> Option<String> {
        let mut lines: Vec<&str> = self.text.lines().collect();
        let own = self.line_of(arm.start)..=self.line_of(arm.end);
        let added = |at: usize| {
            changed
                .added_lines
                .iter()
                .any(|added| added.line == first_line + at)
        };
        if let Some(removed) = changed.replaced_line_counterpart(first_line + line) {
            // The function's own first line holds the wrapper too.
            if line == 0 {
                return None;
            }
            *lines.get_mut(line)? = removed.text.as_str();
        } else if own.clone().all(added) && self.arm_has_its_lines(arm) {
            // Lines that this arm took the place of are not known to be its own.
            if changed.removed_lines.iter().any(|removed| {
                (own.start() + first_line..=own.end() + first_line + 1)
                    .contains(&removed.new_side_line)
            }) {
                return None;
            }
            // Without the arm, no other value of it is there either.
            if line != *own.start() && !self.arm_has_one_value(arm) {
                return None;
            }
            lines.drain(own);
        } else {
            return None;
        }
        let text = lines.join("\n");
        Some(text.strip_prefix(WRAP)?.strip_suffix("\n}")?.to_string())
    }

    /// Whether the arm ends in one expression, without a statement before it or a
    /// choice between two.
    fn arm_has_one_value(&self, arm: &Arm) -> bool {
        let within = |node: &SyntaxNode| {
            let range = node.text_range();
            arm.start < usize::from(range.start()) && usize::from(range.end()) <= arm.end
        };
        self.function
            .syntax()
            .descendants()
            .filter(within)
            .all(|node| {
                if let Some(list) = ast::StmtList::cast(node.clone()) {
                    return list.statements().count() + usize::from(list.tail_expr().is_some())
                        == 1;
                }
                !ast::IfExpr::can_cast(node.kind())
                    && !ast::MatchExpr::can_cast(node.kind())
                    && !ast::LetStmt::can_cast(node.kind())
            })
    }

    /// Whether nothing else stands on the arm's lines.
    fn arm_has_its_lines(&self, arm: &Arm) -> bool {
        let before = self.text[..arm.start].rsplit('\n').next().unwrap_or("");
        let after = self.text[arm.end..].split('\n').next().unwrap_or("");
        before.trim().is_empty() && {
            let after = after.trim();
            let after = after.strip_prefix(',').unwrap_or(after).trim_start();
            after.is_empty() || after.starts_with("//")
        }
    }

    /// The texts that the arm's pattern and guard compare with.
    fn keys(&self, arm: &Arm) -> Vec<Key> {
        let Some((_, selectors)) = self.arms().find(|(own, _)| own == arm) else {
            return Vec::new();
        };
        selectors
            .into_iter()
            .flat_map(|selector| {
                selector
                    .descendants_with_tokens()
                    .filter_map(|element| element.into_token())
                    .filter_map(ast::String::cast)
                    .collect::<Vec<_>>()
            })
            .filter_map(|text| {
                let call = text
                    .syntax()
                    .parent_ancestors()
                    .find_map(ast::MethodCallExpr::cast);
                Some(Key {
                    text: text.value().ok()?.into_owned(),
                    ignores_case: call
                        .and_then(|call| call.name_ref())
                        .is_some_and(|name| name.text() == "eq_ignore_ascii_case"),
                })
            })
            .collect()
    }

    /// The methods called on what may be a `String`, or that a trait gives to
    /// `&str`. The stable methods of `str` itself win on a `&str`.
    fn open_calls(&self) -> Vec<String> {
        self.function
            .syntax()
            .descendants()
            .filter_map(ast::MethodCallExpr::cast)
            .filter_map(|call| {
                let name = plain(call.name_ref()?.text());
                let of_a_trait = matches!(
                    name.as_str(),
                    "as_str" | "as_ref" | "to_string" | "to_owned" | "clone"
                );
                (of_a_trait || !self.is_str(&call.receiver()?)).then_some(name)
            })
            .collect()
    }

    /// Whether `expr` is the parameter, trimmed or not. The parameter's name may
    /// be bound again, so it must be the function's only one.
    fn is_str(&self, expr: &ast::Expr) -> bool {
        match expr {
            ast::Expr::PathExpr(_) => {
                bare_name(expr).is_some_and(|name| name == self.parameter)
                    && self
                        .function
                        .syntax()
                        .descendants()
                        .filter_map(ast::IdentPat::cast)
                        .filter_map(|pattern| pattern.name())
                        .filter(|name| plain(name.text()) == self.parameter)
                        .count()
                        == 1
            }
            ast::Expr::MethodCallExpr(call) => {
                call.name_ref().is_some_and(|name| {
                    matches!(
                        name.text().to_string().as_str(),
                        "trim" | "trim_start" | "trim_end"
                    )
                }) && call.receiver().is_some_and(|text| self.is_str(&text))
            }
            _ => false,
        }
    }

    /// What the function returns for `input`.
    fn run(&self, input: &str) -> Option<Run> {
        let mut reader = Reader {
            body: self,
            names: BTreeMap::from([(self.parameter.clone(), Value::Text(input.to_string()))]),
            taken: Vec::new(),
        };
        let value = match reader.expression(&ast::Expr::BlockExpr(self.function.body()?)) {
            Ok(value) | Err(Stop::Return(value)) => value,
            Err(Stop::Unknown) => return None,
        };
        matches!(value, Value::Outcome(..)).then_some(Run {
            value,
            taken: reader.taken,
        })
    }
}

impl Arm {
    fn of(arm: &ast::MatchArm) -> Option<Self> {
        let range = arm.syntax().text_range();
        Some(Self {
            start: range.start().into(),
            end: range.end().into(),
            value: arm.expr()?.syntax().text_range().start().into(),
        })
    }

    fn of_branch(branch: &ast::IfExpr) -> Option<Self> {
        let then = branch.then_branch()?;
        let list = then.stmt_list()?;
        let first = list
            .statements()
            .next()
            .map(|statement| statement.syntax().text_range())
            .or_else(|| Some(list.tail_expr()?.syntax().text_range()))?;
        Some(Self {
            start: branch.syntax().text_range().start().into(),
            end: then.syntax().text_range().end().into(),
            value: first.start().into(),
        })
    }
}

/// Runs one version of the function for one text.
struct Reader<'b> {
    body: &'b Body,
    names: BTreeMap<String, Value>,
    taken: Vec<Taken>,
}

impl Reader<'_> {
    fn expression(&mut self, expr: &ast::Expr) -> Read {
        match expr {
            ast::Expr::ParenExpr(inner) => self.child(inner.expr()),
            // `&text` and `*text` compare as `text` does.
            ast::Expr::RefExpr(inner) if inner.mut_token().is_none() => self.child(inner.expr()),
            ast::Expr::PrefixExpr(prefix) => {
                let value = self.child(prefix.expr())?;
                match (prefix.op_kind(), value) {
                    (Some(ast::UnaryOp::Not), Value::Bool(value)) => Ok(Value::Bool(!value)),
                    (Some(ast::UnaryOp::Deref), value @ Value::Text(_)) => Ok(value),
                    _ => Ok(Value::Unread),
                }
            }
            ast::Expr::BlockExpr(block) => self.block(block),
            ast::Expr::MatchExpr(selected) => self.select(selected),
            ast::Expr::IfExpr(branch) => {
                let taken = match self.child(branch.condition())? {
                    Value::Bool(taken) => taken,
                    _ => return Err(Stop::Unknown),
                };
                if taken {
                    self.taken
                        .push((Arm::of_branch(branch).ok_or(Stop::Unknown)?, None));
                }
                match (taken, branch.else_branch()) {
                    (true, _) => self.child(branch.then_branch().map(ast::Expr::BlockExpr)),
                    (false, Some(ast::ElseBranch::Block(block))) => {
                        self.expression(&ast::Expr::BlockExpr(block))
                    }
                    (false, Some(ast::ElseBranch::IfExpr(nested))) => {
                        self.expression(&ast::Expr::IfExpr(nested))
                    }
                    (false, None) => Ok(Value::Unit),
                }
            }
            ast::Expr::ReturnExpr(returned) => Err(Stop::Return(self.child(returned.expr())?)),
            ast::Expr::BinExpr(binary) => self.binary(binary),
            ast::Expr::TupleExpr(tuple) if tuple.fields().next().is_none() => Ok(Value::Unit),
            ast::Expr::Literal(literal) => Ok(read_literal(literal)),
            ast::Expr::PathExpr(path) => {
                let path = path.path().and_then(|path| segments(&path));
                let Some(path) = path else {
                    return Ok(Value::Unread);
                };
                if let [name] = path.as_slice()
                    && let Some(value) = self.names.get(name)
                {
                    return Ok(value.clone());
                }
                Ok(self.built(&path, Vec::new()))
            }
            ast::Expr::CallExpr(call) => {
                let callee = match call.expr() {
                    Some(ast::Expr::PathExpr(path)) => path.path().and_then(|path| segments(&path)),
                    _ => None,
                };
                let mut arguments = Vec::new();
                for argument in call.arg_list().into_iter().flat_map(|list| list.args()) {
                    arguments.push(self.expression(&argument)?);
                }
                let Some(callee) = callee else {
                    return unread(expr);
                };
                match (callee.as_slice(), arguments.as_slice()) {
                    ([name], [payload]) if name == "Ok" || name == "Err" => {
                        Ok(Value::Outcome(name == "Ok", Box::new(payload.clone())))
                    }
                    _ => Ok(self.built(&callee, arguments)),
                }
            }
            ast::Expr::MethodCallExpr(call) => {
                let receiver = self.child(call.receiver())?;
                let mut arguments = Vec::new();
                for argument in call.arg_list().into_iter().flat_map(|list| list.args()) {
                    arguments.push(self.expression(&argument)?);
                }
                let name = call
                    .name_ref()
                    .map(|name| name.text().to_string())
                    .unwrap_or_default();
                match receiver {
                    Value::Text(text) => {
                        Ok(text_method(&text, &name, &arguments).unwrap_or(Value::Unread))
                    }
                    _ => Ok(Value::Unread),
                }
            }
            // `text[..]` is the whole text.
            ast::Expr::IndexExpr(index)
                if matches!(index.index(), Some(ast::Expr::RangeExpr(range))
                    if range.syntax().text() == "..") =>
            {
                match self.child(index.base())? {
                    text @ Value::Text(_) => Ok(text),
                    _ => Ok(Value::Unread),
                }
            }
            _ => unread(expr),
        }
    }

    fn child(&mut self, expr: Option<ast::Expr>) -> Read {
        self.expression(&expr.ok_or(Stop::Unknown)?)
    }

    fn block(&mut self, block: &ast::BlockExpr) -> Read {
        if block.modifier().is_some() || block.label().is_some() {
            return Err(Stop::Unknown);
        }
        let list = block.stmt_list().ok_or(Stop::Unknown)?;
        let outside = self.names.clone();
        for statement in list.statements() {
            match statement {
                ast::Stmt::LetStmt(binding) => {
                    let (Some(ast::Pat::IdentPat(name)), None) =
                        (binding.pat(), binding.let_else())
                    else {
                        return Err(Stop::Unknown);
                    };
                    // A value that changes later is not followed.
                    if name.pat().is_some()
                        || name.mut_token().is_some()
                        || name.ref_token().is_some()
                    {
                        return Err(Stop::Unknown);
                    }
                    let value = self.child(binding.initializer())?;
                    // A type may convert the value, as `Cow` or a crate's own does.
                    let value = if binding.ty().is_some() {
                        Value::Unread
                    } else {
                        value
                    };
                    let name = name.name().ok_or(Stop::Unknown)?;
                    self.names.insert(plain(name.text()), value);
                }
                ast::Stmt::ExprStmt(statement) => {
                    self.child(statement.expr())?;
                }
                ast::Stmt::Item(_) => return Err(Stop::Unknown),
            }
        }
        let value = match list.tail_expr() {
            Some(tail) => self.expression(&tail)?,
            None => Value::Unit,
        };
        self.names = outside;
        Ok(value)
    }

    fn select(&mut self, selected: &ast::MatchExpr) -> Read {
        let value = self.child(selected.expr())?;
        let compared_as = match &value {
            Value::Text(text) => Some(text.clone()),
            _ => None,
        };
        let arms = selected.match_arm_list().ok_or(Stop::Unknown)?;
        for arm in arms.arms() {
            let outside = self.names.clone();
            let pattern = arm.pat().ok_or(Stop::Unknown)?;
            let mut takes = self.takes(&pattern, &value)?;
            if takes && let Some(guard) = arm.guard() {
                takes = match self.child(guard.condition())? {
                    Value::Bool(taken) => taken,
                    _ => return Err(Stop::Unknown),
                };
            }
            if takes {
                self.taken
                    .push((Arm::of(&arm).ok_or(Stop::Unknown)?, compared_as));
                let value = self.child(arm.expr())?;
                self.names = outside;
                return Ok(value);
            }
            self.names = outside;
        }
        Err(Stop::Unknown)
    }

    fn takes(&mut self, pattern: &ast::Pat, value: &Value) -> Result<bool, Stop> {
        match pattern {
            ast::Pat::WildcardPat(_) => Ok(true),
            ast::Pat::ParenPat(inner) => self.takes(&inner.pat().ok_or(Stop::Unknown)?, value),
            ast::Pat::OrPat(alternatives) => {
                for alternative in alternatives.pats() {
                    if self.takes(&alternative, value)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            ast::Pat::TuplePat(tuple) if tuple.fields().next().is_none() => {
                Ok(*value == Value::Unit)
            }
            ast::Pat::LiteralPat(literal) => {
                let literal = literal.literal().ok_or(Stop::Unknown)?;
                read_literal(&literal)
                    .differs(value)
                    .map(|differs| !differs)
                    .ok_or(Stop::Unknown)
            }
            // A name in another case may be a constant.
            ast::Pat::IdentPat(binding)
                if binding.pat().is_none() && binding.ref_token().is_none() =>
            {
                let name = plain(binding.name().ok_or(Stop::Unknown)?.text());
                if name.chars().any(char::is_uppercase) || binding.mut_token().is_some() {
                    return Err(Stop::Unknown);
                }
                self.names.insert(name, value.clone());
                Ok(true)
            }
            _ => Err(Stop::Unknown),
        }
    }

    fn binary(&mut self, binary: &ast::BinExpr) -> Read {
        use ast::{BinaryOp, CmpOp, LogicOp};
        let left = self.child(binary.lhs())?;
        match (binary.op_kind(), &left) {
            (Some(BinaryOp::LogicOp(LogicOp::Or)), Value::Bool(true)) => Ok(Value::Bool(true)),
            (Some(BinaryOp::LogicOp(LogicOp::And)), Value::Bool(false)) => Ok(Value::Bool(false)),
            (Some(BinaryOp::Assignment { .. }), _) | (None, _) => Err(Stop::Unknown),
            // Whether the right side runs is not known.
            (Some(BinaryOp::LogicOp(_)), left) if !matches!(left, Value::Bool(_)) => {
                unread(&binary.rhs().ok_or(Stop::Unknown)?)
            }
            (Some(op), _) => {
                let right = self.child(binary.rhs())?;
                Ok(match (op, left, right) {
                    (BinaryOp::LogicOp(_), Value::Bool(_), right @ Value::Bool(_)) => right,
                    (BinaryOp::ArithOp(ast::ArithOp::BitOr), Value::Bool(a), Value::Bool(b)) => {
                        Value::Bool(a | b)
                    }
                    (BinaryOp::ArithOp(ast::ArithOp::BitAnd), Value::Bool(a), Value::Bool(b)) => {
                        Value::Bool(a & b)
                    }
                    (
                        BinaryOp::CmpOp(CmpOp::Eq { negated }),
                        Value::Text(left),
                        Value::Text(right),
                    ) => Value::Bool((left == right) != negated),
                    _ => Value::Unread,
                })
            }
        }
    }

    /// A value of the parsed type spelled in its own `impl`.
    fn built(&self, path: &[String], fields: Vec<Value>) -> Value {
        let own = |name: &String| name == "Self" || *name == self.body.type_name;
        match path {
            [name] if own(name) => Value::Built(String::new(), fields),
            // `Self::name` may be a function or a constant; the caller asks the
            // type for its variants.
            [owner, name] if own(owner) => Value::Built(name.clone(), fields),
            _ => Value::Unread,
        }
    }
}

/// A value that is not read. An expression that may leave the function, or
/// that runs a macro, gives no answer.
fn unread(expr: &ast::Expr) -> Read {
    if expr.syntax().descendants().any(|node| leaves(&node)) {
        Err(Stop::Unknown)
    } else {
        Ok(Value::Unread)
    }
}

fn leaves(node: &SyntaxNode) -> bool {
    ast::TryExpr::can_cast(node.kind())
        || ast::ReturnExpr::can_cast(node.kind())
        || ast::BreakExpr::can_cast(node.kind())
        || ast::ContinueExpr::can_cast(node.kind())
        || ast::MacroCall::cast(node.clone()).is_some_and(|call| {
            call.path()
                .is_none_or(|path| path.syntax().text() != "format")
                || call
                    .syntax()
                    .text()
                    .to_string()
                    .contains(['?', '!', '|', '{'])
                    && !is_plain_format(&call)
        })
}

/// `format!(..)` whose arguments hold no `?` and no other macro.
fn is_plain_format(call: &ast::MacroCall) -> bool {
    call.token_tree().is_some_and(|tree| {
        tree.syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .all(|token| !matches!(token.text(), "?" | "!" | "return"))
    })
}

/// The methods of `str` that are read, and the conversions that keep its text. A
/// trait may answer them on a `String` ([`a_trait_may_answer`]).
fn text_method(text: &str, name: &str, arguments: &[Value]) -> Option<Value> {
    let kept = |text: &str| Some(Value::Text(text.to_string()));
    match (name, arguments) {
        ("as_str" | "as_ref" | "to_string" | "to_owned" | "clone", []) => kept(text),
        ("trim", []) => kept(text.trim()),
        ("trim_start", []) => kept(text.trim_start()),
        ("trim_end", []) => kept(text.trim_end()),
        ("to_ascii_lowercase", []) => kept(&text.to_ascii_lowercase()),
        ("to_ascii_uppercase", []) => kept(&text.to_ascii_uppercase()),
        ("to_lowercase", []) => kept(&text.to_lowercase()),
        ("to_uppercase", []) => kept(&text.to_uppercase()),
        ("is_empty", []) => Some(Value::Bool(text.is_empty())),
        ("eq_ignore_ascii_case", [Value::Text(other)]) => {
            Some(Value::Bool(text.eq_ignore_ascii_case(other)))
        }
        ("starts_with", [Value::Text(other)]) => Some(Value::Bool(text.starts_with(other))),
        ("ends_with", [Value::Text(other)]) => Some(Value::Bool(text.ends_with(other))),
        ("contains", [Value::Text(other)]) => Some(Value::Bool(text.contains(other))),
        _ => None,
    }
}

/// Whether a trait of the workspace may have a method that one of `bodies`
/// calls, now or before this diff: implemented for `String`, it answers in the
/// place of the standard method. Which types a trait is implemented for is not
/// asked, because an alias, a parameter or a macro can name them.
fn a_trait_may_answer(bodies: &[&Body], old: &OldSources, index: &RustIndex) -> bool {
    let called: BTreeSet<String> = bodies.iter().flat_map(|body| body.open_calls()).collect();
    let functions_named = |text: &str, name: &str| {
        whole_word_offsets(text, name).into_iter().any(|at| {
            let before = text[..at].trim_end().trim_end_matches("r#").trim_end();
            before.ends_with("fn")
        })
    };
    let declares = |source: &str| {
        let may = |text: &str| called.iter().any(|name| functions_named(text, name));
        // The parse is for a file that spells such a function anywhere.
        may(source)
            && parse_clean_source_file(source).is_none_or(|parse| {
                parse.tree().syntax().descendants().any(|node| {
                    (ast::Trait::can_cast(node.kind())
                        || ast::MacroCall::can_cast(node.kind())
                        || ast::MacroRules::can_cast(node.kind())
                        || ast::MacroDef::can_cast(node.kind()))
                        && may(&node.text().to_string())
                })
            })
    };
    !called.is_empty()
        && (index.files().values().any(|facts| declares(&facts.source))
            || old.values().flatten().any(|source| declares(source)))
}

/// Whether the workspace may have a `from_str` that is not the standard trait's:
/// one that is declared, or that a macro or an included file adds.
fn another_from_str_is_declared(index: &RustIndex) -> bool {
    let mut declared = 0;
    for function in index.functions() {
        if plain(&function.name) != "from_str" {
            continue;
        }
        declared += 1;
        let standard = match &function.item.container {
            FunctionContainer::Free => true,
            FunctionContainer::TraitImpl { trait_path, .. } => {
                trait_path.rsplit("::").next() == Some("FromStr")
            }
            _ => false,
        };
        if !standard {
            return true;
        }
    }
    let mut spelled = 0;
    for facts in index.files().values() {
        if facts.source.contains("include!") {
            return true;
        }
        spelled += whole_word_offsets(&facts.source, "from_str")
            .into_iter()
            .filter(|at| facts.source[..*at].trim_end().ends_with("fn"))
            .count();
    }
    spelled > declared
}

/// Whether this diff gives a type of the file another `==`: the old one may have
/// held for any two values.
fn equality_is_new(changed: &ChangedFile, type_name: &str) -> bool {
    let removed = || changed.removed_lines.iter().map(|line| line.text.as_str());
    let written = |line: &str| {
        line.contains("PartialEq") && (line.contains(" for ") || line.contains("impl"))
    };
    let mut added = changed
        .added_lines
        .iter()
        .filter(|line| line.text.contains("PartialEq"))
        .peekable();
    removed().any(written)
        || added.peek().is_some()
            && !removed().any(|line| line.contains("PartialEq"))
            // A type that the diff adds has no line of its own among the removed.
            && (added.any(|line| !line.text.contains("derive"))
                || removed().any(|line| {
                    line.contains("derive") || line.contains('!') && line.contains(type_name)
                }))
}

/// Whether this diff removes a constant or a function called `name`, which the
/// old `Self::name` then was.
fn was_another_item(name: &str, changed: &ChangedFile) -> bool {
    changed.removed_lines.iter().any(|line| {
        whole_word_offsets(&line.text, name).into_iter().any(|at| {
            let before = line.text[..at].trim_end().trim_end_matches("r#").trim_end();
            before.ends_with("const") || before.ends_with("fn")
        })
    })
}

fn read_literal(literal: &ast::Literal) -> Value {
    match literal.kind() {
        ast::LiteralKind::Bool(value) => Value::Bool(value),
        ast::LiteralKind::String(text) => match text.value() {
            Ok(text) => Value::Text(text.into_owned()),
            Err(_) => Value::Unread,
        },
        ast::LiteralKind::IntNumber(number) => match number.value() {
            Ok(value)
                if number
                    .suffix()
                    .is_none_or(|suffix| !suffix.starts_with('f')) =>
            {
                Value::Int(value)
            }
            _ => Value::Unread,
        },
        _ => Value::Unread,
    }
}

/// How the test spells the type it parses.
enum Parsed {
    /// `"..".parse::<T>()`, or `let value: T = "..".parse()..`.
    Parse(Vec<String>),
    /// `T::from_str("..")`.
    Call(Vec<String>),
}

/// Which `from_str`, and which test, as a file and a first line.
pub(super) type FromStrPinKey = ((PathBuf, usize), (PathBuf, usize));

/// An assertion on a parsed text, and what the new `from_str` does with it.
#[derive(Clone, Debug)]
pub(super) struct FromStrPin {
    /// Its place among the test's assertions.
    assertion: usize,
    input: String,
    expects: Expects,
    now: Run,
}

/// Every assertion of `test` that this module reads, or `None` when one of them
/// fails on the new code.
fn read_pins(
    test: &TestSummary,
    new: &Body,
    mut expects: impl FnMut(&Pin) -> Option<Expects>,
) -> Option<Vec<FromStrPin>> {
    let body = TestBody::read(test)?;
    let mut pins = Vec::new();
    for (assertion, oracle) in test.assertions.iter().enumerate() {
        let Some(pin) = Pin::read(&body, oracle) else {
            continue;
        };
        let Some(now) = new.run(&pin.input) else {
            continue;
        };
        let Some(expects) = expects(&pin) else {
            continue;
        };
        if expects.holds_for(&now.value) == Some(false) {
            return None;
        }
        pins.push(FromStrPin {
            assertion,
            input: pin.input,
            expects,
            now,
        });
    }
    Some(pins)
}

const STANDARD: &[&str] = &["str", "FromStr"];

/// Names in the code before the diff.
struct Before<'a> {
    builds: Builds<'a>,
    /// The file of the changed `from_str`, and its lines there before.
    file: &'a std::path::Path,
    lines: std::ops::RangeInclusive<usize>,
    /// What each path of a test named, by the test's module.
    same: BTreeMap<(ModuleKey, Vec<String>), bool>,
}

impl<'a> Before<'a> {
    /// Whether `path` in the test module `here` was the type of the changed
    /// `from_str` before the diff too, or nothing: the test then did not build.
    fn named_the_same(
        &mut self,
        path: &[String],
        here: &Module,
        names: &Names,
        index: &'a RustIndex,
    ) -> bool {
        let key = (here.key(), path.to_vec());
        if let Some(same) = self.same.get(&key) {
            return *same;
        }
        let old = self.builds.like(index, names);
        old.restart();
        let read = || {
            let function = old.function_at(self.file, "from_str", self.lines.clone())?;
            let item = function.syntax().ancestors().find_map(ast::Impl::cast)?;
            let target = implementing_type(&item, self.file, STANDARD, &old)?;
            let asking = old.module_like(here)?;
            // The old text of a file with unit tests lacks what the diff adds to
            // them, so their own import is read from the new one.
            let imported = (!names.is_test_target())
                .then(|| names.imported(here, path))
                .flatten();
            let certain = names.is_test_target() || imported.is_some();
            let mut path = imported.unwrap_or_else(|| path.to_vec());
            for _ in asking.depth()..here.depth() {
                match path.first().map(String::as_str) {
                    Some("super") => drop(path.remove(0)),
                    // `use super::*` in a test module reads the one around it.
                    Some("self") => return None,
                    _ => {}
                }
            }
            old.restart();
            let named = old.type_named(&asking, &path);
            Some(named.map_or_else(|| certain && old.found_nothing(), |named| named == target))
        };
        let same = read().unwrap_or(false);
        self.same.insert(key, same);
        same
    }
}

/// `assert_eq!(<parsed>, <expected>)`.
struct Pin {
    input: String,
    parsed: Parsed,
    /// The test takes the value out with `unwrap()`, `expect(..)` or `?`.
    unwrapped: bool,
    expected: ast::Expr,
}

impl Pin {
    fn read(body: &TestBody, oracle: &OracleFact) -> Option<Self> {
        if !matches!(
            oracle.kind,
            OracleKind::ExactValue
                | OracleKind::WholeObjectEquality
                | OracleKind::ExactErrorVariant
        ) || oracle.strength != OracleStrength::Strong
            || !oracle.text.trim_start().starts_with("assert_eq!")
            || !body.runs_at_top_level(oracle)
        {
            return None;
        }
        let [left, right] = assertion_comparison_operands(&oracle.text)?;
        let (left, right) = (parse_expression(left)?, parse_expression(right)?);
        let ((input, parsed, unwrapped), expected) =
            match (Self::parsed(body, &left), Self::parsed(body, &right)) {
                (Some(parsed), None) => (parsed, right),
                (None, Some(parsed)) => (parsed, left),
                _ => return None,
            };
        Some(Self {
            input,
            parsed,
            unwrapped,
            expected,
        })
    }

    fn parsed(body: &TestBody, expr: &ast::Expr) -> Option<(String, Parsed, bool)> {
        let mut annotated = None;
        let bound = bare_name(expr).and_then(|name| body.sole_let(&name, false));
        let expr = match bound {
            Some(binding) => {
                annotated = binding.ty();
                binding.initializer()?
            }
            None => expr.clone(),
        };
        let (call, unwrapped) = match &expr {
            ast::Expr::MethodCallExpr(outer)
                if matches!(
                    outer.name_ref()?.text().to_string().as_str(),
                    "unwrap" | "expect"
                ) =>
            {
                (outer.receiver()?, true)
            }
            // An `Err` ends the test, which then fails.
            ast::Expr::TryExpr(outer) => (outer.expr()?, true),
            _ => (expr, false),
        };
        // Another annotation than the unwrapped type is not read.
        if annotated.is_some() && !unwrapped {
            return None;
        }
        match call {
            ast::Expr::CallExpr(call) => {
                let ast::Expr::PathExpr(callee) = call.expr()? else {
                    return None;
                };
                let mut path = segments(&callee.path()?)?;
                let mut arguments = call.arg_list()?.args();
                let (Some(text), None) = (arguments.next(), arguments.next()) else {
                    return None;
                };
                (path.pop()? == "from_str" && !path.is_empty()).then_some(())?;
                Some((spelled_text(body, &text)?, Parsed::Call(path), unwrapped))
            }
            // A `&str` has an inherent `parse`, which no trait can replace.
            ast::Expr::MethodCallExpr(call) => {
                let text = call.receiver()?;
                if call.name_ref()?.text() != "parse" || call.arg_list()?.args().next().is_some() {
                    return None;
                }
                let target = match call.syntax().children().find_map(ast::GenericArgList::cast) {
                    Some(list) => {
                        let mut arguments = list.generic_args();
                        let (Some(ast::GenericArg::TypeArg(target)), None) =
                            (arguments.next(), arguments.next())
                        else {
                            return None;
                        };
                        target.ty()?
                    }
                    None => annotated?,
                };
                Some((
                    spelled_text(body, &text)?,
                    Parsed::Parse(type_path(&target)?),
                    unwrapped,
                ))
            }
            _ => None,
        }
    }

    /// What the assertion expects, when it parses the type of the `impl` `item`.
    fn expects<'a>(
        &self,
        test: &TestSummary,
        item: &ast::Impl,
        index: &'a RustIndex,
        builds: &mut Builds<'a>,
        before: &mut Before<'a>,
        rivals: &OnceCell<bool>,
    ) -> Option<Expects> {
        let names = builds.of_test(index, &test.file)?;
        names.restart();
        let target = implementing_type(item, before.file, STANDARD, &names)?;
        let (Parsed::Parse(path) | Parsed::Call(path)) = &self.parsed;
        let here = asking_module(test, path.first()?, &names)?;
        if names.type_named(&here, path)? != target
            || !before.named_the_same(path, &here, &names, index)
        {
            return None;
        }
        // `T::from_str` may be a function of the type itself or of another trait.
        if matches!(self.parsed, Parsed::Call(_))
            && *rivals.get_or_init(|| another_from_str_is_declared(index))
        {
            return None;
        }
        let variants = match &target.item {
            ast::Item::Enum(item) => item
                .variant_list()?
                .variants()
                // Another item may answer for a variant that this build leaves out.
                .filter(|variant| {
                    !variant
                        .attrs()
                        .any(|attr| attr.syntax().text().to_string().contains("cfg"))
                })
                .map(|variant| Some(plain(variant.name()?.text())))
                .collect::<Option<_>>()?,
            _ => Vec::new(),
        };
        let context = Context {
            test,
            here,
            target: &target,
            variants: &variants,
            names: &names,
        };
        Some(Expects {
            unwrapped: self.unwrapped,
            value: context.read(&self.expected),
            compares_as_derived: derives_equality(&target.item),
            variants,
        })
    }
}

/// The string literal that `expr` is, itself or as the test's only binding of a
/// name to it.
fn spelled_text(body: &TestBody, expr: &ast::Expr) -> Option<String> {
    let bound = bare_name(expr).and_then(|name| body.sole_let(&name, false));
    let literal = match &bound {
        Some(binding) if binding.ty().is_none() => binding.initializer()?,
        Some(_) => return None,
        None => expr.clone(),
    };
    let ast::Expr::Literal(literal) = literal else {
        return None;
    };
    match read_literal(&literal) {
        Value::Text(text) => Some(text),
        _ => None,
    }
}

fn derives_equality(item: &ast::Item) -> bool {
    let attributes: Vec<ast::Attr> = match item {
        ast::Item::Enum(item) => item.attrs().collect(),
        ast::Item::Struct(item) => item.attrs().collect(),
        _ => Vec::new(),
    };
    attributes.iter().any(|attr| {
        let text = super::display_text_flow::names::spelled(attr);
        text.strip_prefix("derive(")
            .and_then(|names| names.strip_suffix(')'))
            .is_some_and(|names| names.split(',').any(|name| name == "PartialEq"))
    })
}

/// Reads the expected side of an assertion.
struct Context<'c, 'a> {
    test: &'c TestSummary,
    here: Rc<Module>,
    target: &'c Declared,
    variants: &'c [String],
    names: &'c Names<'a>,
}

impl Context<'_, '_> {
    fn read(&self, expr: &ast::Expr) -> Value {
        match expr {
            ast::Expr::ParenExpr(inner) => inner.expr().map_or(Value::Unread, |it| self.read(&it)),
            ast::Expr::Literal(literal) => read_literal(literal),
            ast::Expr::TupleExpr(tuple) if tuple.fields().next().is_none() => Value::Unit,
            ast::Expr::MethodCallExpr(call)
                if call.name_ref().is_some_and(|name| {
                    matches!(name.text().to_string().as_str(), "to_string" | "to_owned")
                }) =>
            {
                match call.receiver().map(|text| self.read(&text)) {
                    Some(text @ Value::Text(_)) => text,
                    _ => Value::Unread,
                }
            }
            ast::Expr::PathExpr(path) => path
                .path()
                .and_then(|path| segments(&path))
                .map_or(Value::Unread, |path| self.built(&path, Vec::new())),
            ast::Expr::CallExpr(call) => {
                let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
                    return Value::Unread;
                };
                let Some(path) = callee.path().and_then(|path| segments(&path)) else {
                    return Value::Unread;
                };
                let arguments: Vec<Value> = call
                    .arg_list()
                    .into_iter()
                    .flat_map(|list| list.args())
                    .map(|argument| self.read(&argument))
                    .collect();
                match (path.as_slice(), arguments.as_slice()) {
                    ([name], [payload]) if name == "Ok" || name == "Err" => {
                        Value::Outcome(name == "Ok", Box::new(payload.clone()))
                    }
                    _ => self.built(&path, arguments),
                }
            }
            _ => Value::Unread,
        }
    }

    fn built(&self, path: &[String], fields: Vec<Value>) -> Value {
        let read = || {
            let first = path.first()?;
            asking_module(self.test, first, self.names)?;
            if let Some(Target::Item(item)) = self.names.path(&self.here, path, Namespace::Function)
            {
                return (matches!(item.item, ast::Item::Struct(_)) && item == *self.target)
                    .then(String::new);
            }
            let (name, owner) = path.split_last()?;
            (self.variants.contains(name)
                && self.names.type_named(&self.here, owner)? == *self.target)
                .then(|| name.clone())
        };
        read().map_or(Value::Unread, |name| Value::Built(name, fields))
    }
}

/// The expected side of an assertion on the parsed type.
#[derive(Clone, Debug)]
struct Expects {
    unwrapped: bool,
    value: Value,
    /// `==` on the type compares variants and fields.
    compares_as_derived: bool,
    variants: Vec<String>,
}

impl Expects {
    /// Whether the assertion holds when `from_str` returns `outcome`; `None`
    /// when that is not known.
    fn holds_for(&self, outcome: &Value) -> Option<bool> {
        let Value::Outcome(is_ok, returned) = outcome else {
            return None;
        };
        let expected = if self.unwrapped {
            // The `unwrap` of an `Err` panics.
            if !is_ok {
                return Some(false);
            }
            &self.value
        } else {
            let Value::Outcome(expects_ok, expected) = &self.value else {
                return None;
            };
            if expects_ok != is_ok {
                return Some(false);
            }
            expected
        };
        // An associated function or constant spells a value like a variant.
        if let Value::Built(name, _) = returned.as_ref()
            && !(name.is_empty() || self.variants.contains(name))
        {
            return None;
        }
        if matches!(returned.as_ref(), Value::Built(..)) && !self.compares_as_derived {
            return None;
        }
        returned.differs(expected).map(|differs| !differs)
    }
}
