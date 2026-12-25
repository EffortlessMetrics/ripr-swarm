//! #20831: whether the tests of a change all agree with both of its versions.
//!
//! An assertion whose operands have one value on both versions observes nothing
//! of a change that another input shows. It says nothing against the test when
//! no input shows the change: `price * qty` rewritten as `qty * price` has one
//! value everywhere, and the test that pins it still pins the behavior. So the
//! versions are run on the numbers and texts the code and its tests spell, and
//! the question is asked only when one of these inputs tells them apart.
//!
//! One assertion that tells the versions apart is enough for the tests to
//! notice the change, wherever it stands. An exact assertion on the owner that
//! is not read may be that one, so it leaves the credit as it was, and so does
//! a test that may run the owner without naming it.

use super::Operand;
use super::float::{Float, Width};
use super::{
    BodyOwner, Constants, OperandFiles, Reading, Receiver, baseline_text, invisibility_operands,
    mask_comments_and_strings, parse_clean_source_file_memoized,
};
use crate::analysis::facts::{FunctionSummary, TestFact as TestSummary};
use crate::domain::OracleStrength;
use ra_ap_syntax::{
    AstNode, AstToken, SyntaxKind, SyntaxToken, ast,
    ast::{HasAttrs, HasName},
};
use std::cell::OnceCell;
use std::rc::Rc;

/// How many inputs an owner is tried on.
const MAX_INPUTS: usize = 512;
/// How many numbers and how many texts an input is made from.
const MAX_SEEDS: usize = 48;

/// Whether some assertion of `tests` calls the owner or a forwarder, none of
/// them tells the versions apart or may do so, and another input does.
/// `sources` are the owner's file and the files of the tests.
pub(in crate::analysis) fn tests_agree_on_the_change<'a>(
    owner: &'a FunctionSummary,
    forwarders: &[&'a FunctionSummary],
    change: Option<(&str, &str)>,
    tests: &[&'a TestSummary],
    sources: &[&str],
    files: OperandFiles<'a>,
) -> bool {
    let current = owner.body.as_str();
    let Some(baseline) = baseline_text(current, change, files.old_owner) else {
        return false;
    };
    let Some(body) = BodyOwner::read(current, &baseline).map(Rc::new) else {
        return false;
    };
    let receiver = files
        .owner_source
        .and_then(|source| Receiver::read(owner, source))
        .map(Rc::new);
    let mut agreeing = None;
    for test in tests {
        // Read with the first assertion that needs them.
        let constants = OnceCell::new();
        for assertion in &test.assertions {
            let Some(mut reading) = Reading::of(owner, forwarders, test, &assertion.text, files)
            else {
                continue;
            };
            let operands = invisibility_operands(&assertion.text, reading.test_body);
            let holds_call = reading.call_tokens(&mask_comments_and_strings(&assertion.text)) > 0
                || operands.iter().any(|operand| {
                    reading.may_hold_call(operand.binding.as_deref().unwrap_or(&operand.text), 0)
                });
            // #20986: an assertion after the call reads what the owner wrote.
            if !holds_call && (!body.writes_any() || reading.call_tokens(&test.body) == 0) {
                continue;
            }
            reading.body_owner = Some(Rc::clone(&body));
            reading.receiver = receiver.clone();
            reading.constants = Rc::clone(
                constants.get_or_init(|| Rc::new(Constants::read(owner, &baseline, test, files))),
            );
            let agrees = if holds_call {
                reading.agree(&operands).filter(|_| !operands.is_empty())
            } else {
                reading.leaves_one_value(&operands)
            };
            match agrees {
                Some(true) => agreeing = Some(reading),
                Some(false) => return false,
                None if assertion.strength == OracleStrength::Strong => return false,
                None => {}
            }
        }
    }
    if agreeing.is_none() || run_by_another_name(owner, forwarders, tests, sources) {
        return false;
    }
    agreeing.is_some_and(|reading| {
        let texts = tests.iter().map(|test| test.body.as_str());
        let seeds = Seeds::read([current, baseline.as_str()].into_iter().chain(texts));
        body.separates(&reading, &seeds)
    })
}

/// Whether one of `tests` may run the owner through something else than a call
/// that names it or a forwarder: a function of these files that calls it
/// (`fn check(n: u64) { assert_eq!(owner(n), 7); }`), a value that holds it
/// (`const F: fn(u64) -> u64 = owner;`) or an import that renames it. A file
/// that does not parse cannot show that none does.
fn run_by_another_name(
    owner: &FunctionSummary,
    forwarders: &[&FunctionSummary],
    tests: &[&TestSummary],
    sources: &[&str],
) -> bool {
    let mut mentions: Vec<Mention> = Vec::new();
    for source in sources {
        let Some(parse) = parse_clean_source_file_memoized(source) else {
            return true;
        };
        for token in parse
            .tree()
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.kind() == SyntaxKind::IDENT)
        {
            let named = token.text() == owner.name;
            let around = token
                .parent_ancestors()
                .skip_while(|node| {
                    ast::Name::can_cast(node.kind()) || ast::NameRef::can_cast(node.kind())
                })
                .find_map(|node| {
                    (ast::Fn::can_cast(node.kind()) || ast::UseTree::can_cast(node.kind()))
                        .then_some(node)
                });
            let declares = token
                .parent()
                .is_some_and(|parent| ast::Name::can_cast(parent.kind()));
            match around {
                _ if declares => {}
                Some(node) if ast::UseTree::can_cast(node.kind()) => {
                    if named && ast::UseTree::cast(node).is_some_and(|leaf| leaf.rename().is_some())
                    {
                        return true;
                    }
                }
                Some(node) => {
                    if named && !is_called(&token) {
                        return true;
                    }
                    let Some(function) = ast::Fn::cast(node) else {
                        continue;
                    };
                    let is_test = function
                        .attrs()
                        .any(|attribute| attribute.syntax().text().to_string().contains("test"));
                    let is_implicit = function
                        .syntax()
                        .ancestors()
                        .find_map(ast::Impl::cast)
                        .is_some_and(|block| block.trait_().is_some());
                    if let Some(from) = function.name() {
                        mentions.push(Mention {
                            from: from.text().to_string(),
                            is_test,
                            is_implicit,
                            name: token.text().to_string(),
                        });
                    }
                }
                None if named => return true,
                None => {}
            }
        }
    }
    // The functions that run the owner, directly or through one another.
    let mut runs: Vec<&str> = vec![owner.name.as_str()];
    while let Some(next) = mentions.iter().find(|mention| {
        !mention.is_test
            && runs.contains(&mention.name.as_str())
            && !runs.contains(&mention.from.as_str())
    }) {
        runs.push(&next.from);
    }
    if mentions.iter().any(|mention| {
        mention.is_implicit && mention.from != owner.name && runs.contains(&mention.name.as_str())
    }) {
        return true;
    }
    mentions
        .iter()
        .filter(|mention| mention.is_test && runs.contains(&mention.name.as_str()))
        .any(|mention| {
            if mention.name == owner.name {
                !tests.iter().any(|test| test.name == mention.from)
            } else {
                !forwarders
                    .iter()
                    .any(|forwarder| forwarder.name == mention.name)
            }
        })
}

/// One name a function's text spells.
struct Mention {
    from: String,
    is_test: bool,
    /// Whether it is a trait's method, which an operator or a macro may call.
    is_implicit: bool,
    name: String,
}

/// Whether `token` is what a call calls. A macro's tokens are read too.
fn is_called(token: &SyntaxToken) -> bool {
    std::iter::successors(token.next_token(), SyntaxToken::next_token)
        .find(|next| !next.kind().is_trivia())
        .is_some_and(|next| next.kind() == SyntaxKind::L_PAREN)
}

/// The numbers and texts to try an owner on.
pub(super) struct Seeds {
    pub(super) numbers: Vec<i128>,
    pub(super) texts: Vec<String>,
    decimals: Vec<f64>,
}

impl Seeds {
    fn read<'a>(sources: impl Iterator<Item = &'a str>) -> Self {
        let mut seeds = Self {
            numbers: vec![0, 1, 2, 3, 7, -1],
            texts: ["", "a", "ab"].map(str::to_string).to_vec(),
            decimals: Vec::new(),
        };
        for source in sources {
            if seeds.numbers.len() >= MAX_SEEDS && seeds.texts.len() >= MAX_SEEDS {
                break;
            }
            let Some(parse) = parse_clean_source_file_memoized(source) else {
                continue;
            };
            for token in parse
                .tree()
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
            {
                if let Some(number) = ast::IntNumber::cast(token.clone()) {
                    if let Ok(value) = number.value()
                        && let Ok(value) = i128::try_from(value)
                    {
                        for value in [value, value + 1, value - 1, -value] {
                            keep(&mut seeds.numbers, value);
                        }
                    }
                } else if let Some(number) = ast::FloatNumber::cast(token.clone()) {
                    if let Ok(value) = number.value_string().parse() {
                        keep(&mut seeds.decimals, value);
                    }
                } else if let Some(text) = ast::String::cast(token)
                    && let Ok(text) = text.value()
                {
                    keep(&mut seeds.texts, text.into_owned());
                }
            }
        }
        seeds
    }

    /// The decimals, and the whole numbers with a half after each.
    pub(super) fn floats(&self, ty: Width) -> Vec<Operand> {
        let whole = self.numbers.iter().filter_map(|value| {
            let value = i32::try_from(*value).ok()?;
            Some([f64::from(value), f64::from(value) + 0.5])
        });
        self.decimals
            .iter()
            .copied()
            .chain(whole.flatten())
            .filter_map(|value| Float::literal(value, None)?.held(ty))
            .map(Operand::Float)
            .collect()
    }
}

fn keep<T: PartialEq>(kept: &mut Vec<T>, value: T) {
    if kept.len() < MAX_SEEDS && !kept.contains(&value) {
        kept.push(value);
    }
}

/// Up to [`MAX_INPUTS`] ways to take one value from each of `choices`: every
/// one when they are that few, and a fixed spread of them otherwise.
pub(super) fn combinations(choices: &[Vec<Operand>]) -> impl Iterator<Item = Vec<Operand>> {
    let all = choices
        .iter()
        .try_fold(1usize, |all, of| all.checked_mul(of.len()))
        .filter(|all| *all <= MAX_INPUTS);
    (0..all.unwrap_or(MAX_INPUTS)).filter_map(move |round| {
        let mut rest = round;
        choices
            .iter()
            .enumerate()
            .map(|(position, of)| {
                let at = if all.is_some() {
                    let at = rest % of.len();
                    rest /= of.len();
                    at
                } else {
                    // A different stride for each position, so that the
                    // positions do not move together.
                    let mixed = (round * 2 + 1)
                        .wrapping_mul(0x9E37_79B1)
                        .rotate_left(u32::try_from(position * 11 % 32).ok()?);
                    (mixed >> 7) % of.len()
                };
                of.get(at).cloned()
            })
            .collect()
    })
}
