//! The inputs tried to find a call that tells two versions apart.

use super::super::code_name_tokens;
use super::context::{Context, Record};
use super::decimals::{self, FloatType};
use super::durations;
use super::grid::separation_grid;
use super::lists::{MAX_PARTS, example_lists};
use super::machine::Machine;
use super::reader::{Program, Type, declared, type_of_the_file};
use super::texts::example_texts;
use super::values::{Data, optional};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, ast};
use std::time::Duration;

/// The parameters, and parts of parameters, whose values are varied.
const MAX_INPUTS: usize = 4;

/// How deep the examples of a type nest: a record may hold a list of itself.
const MAX_DEPTH: usize = 4;

/// The records or tuples tried inside an `Option` or a list.
const MAX_WHOLES: usize = 8;

/// Tried beside the grid: a remainder, a shift or a cast may differ only below
/// zero or above a signed byte.
const SIGN_AND_WIDTH: [i128; 2] = [-1, 200];

/// Whether the two versions return different values, or leave different ones
/// in what they may write, at some input.
pub(super) fn versions_differ(
    (current_text, current): &(&str, Program),
    (baseline_text, baseline): &(&str, Program),
    context: &Context<'_>,
) -> bool {
    let differ = |parameters: &[(Option<String>, Type)]| {
        let start = parameters
            .iter()
            .map(|(_, ty)| example(ty, context, false, MAX_DEPTH))
            .collect::<Option<Vec<Data>>>()?;
        let mut examples = Examples {
            versions: [current_text, baseline_text],
            varied: 0,
            context,
        };
        let inputs = examples.of_parameters(parameters)?;
        let sizes: Vec<usize> = inputs.iter().map(|input| input.len().max(1)).collect();
        for mut call in 0..sizes.iter().product::<usize>() {
            let mut chosen = Vec::new();
            for (input, size) in inputs.iter().zip(&sizes) {
                chosen.push(input.get(call % size));
                call /= size;
            }
            let mut chosen = chosen.into_iter();
            let mut arguments = start.clone();
            for argument in &mut arguments {
                fill(argument, &mut chosen)?;
            }
            let new = Machine::owner_at(current, arguments.clone());
            let old = Machine::owner_at(baseline, arguments);
            if let (Some(new), Some(old)) = (new, old)
                && !new.same(&old)
            {
                return Some(());
            }
        }
        None
    };
    let Some(owner) = current.functions.first() else {
        return false;
    };
    // A parameter with a trait is tried as each type that has it.
    let implementers = |ty: &Type| match ty {
        Type::Implementer(name) => context.implementers(name),
        _ => Vec::new(),
    };
    let parameters = owner.parameters.iter();
    let ways = parameters.map(|(_, ty)| implementers(ty).len()).max();
    (0..ways.unwrap_or(0).max(1)).any(|way| {
        let parameters = owner.parameters.iter().map(|(name, ty)| {
            let found = implementers(ty);
            let ty = match found.get(way % found.len().max(1)) {
                Some(found) => type_of_the_file(found, context),
                None => ty.clone(),
            };
            (name.clone(), ty)
        });
        differ(&parameters.collect::<Vec<_>>()).is_some()
    })
}

struct Examples<'a, 'c> {
    versions: [&'a str; 2],
    /// How many inputs are varied: with fewer, each takes more values.
    varied: usize,
    context: &'a Context<'c>,
}

impl Examples<'_, '_> {
    /// The values to try for each input of an owner, in the order in which its
    /// arguments hold them; none for an input that keeps the one it has. Where
    /// there are too many inputs, those in fields that no version names keep
    /// theirs, and so do the last ones.
    fn of_parameters(&mut self, parameters: &[(Option<String>, Type)]) -> Option<Vec<Vec<Data>>> {
        let mut inputs = Vec::new();
        for (_, ty) in parameters {
            self.add_inputs(ty, true, &mut inputs)?;
        }
        let vary_all = inputs.len() <= MAX_INPUTS;
        let mut varies = Vec::new();
        for (ty, named) in &inputs {
            let varied = (vary_all || *named) && self.varied < MAX_INPUTS && *ty != Type::Other;
            self.varied += usize::from(varied);
            varies.push(varied);
        }
        let inputs = inputs.iter().zip(varies);
        let inputs = inputs.map(|((ty, _), varies)| {
            if varies {
                self.of_type(ty, MAX_DEPTH)
            } else {
                Vec::new()
            }
        });
        Some(inputs.collect())
    }

    /// Adds the inputs in a value of the type, each with whether a version
    /// names the parameter or field that holds it.
    fn add_inputs(&self, ty: &Type, named: bool, inputs: &mut Vec<(Type, bool)>) -> Option<()> {
        match ty {
            Type::Record(name) => {
                for (field, ty) in self.context.record(name)?.fields() {
                    let mut versions = self.versions.iter();
                    let named = versions.any(|version| code_name_tokens(version, field) > 0);
                    self.add_inputs(&declared(ty, None, self.context)?, named, inputs)?;
                }
            }
            Type::Tuple(parts) => {
                for part in parts {
                    self.add_inputs(part, named, inputs)?;
                }
            }
            // Only a parameter itself stands for each type with the trait.
            Type::Implementer(_) => return None,
            ty => inputs.push((ty.clone(), named)),
        }
        Some(())
    }

    fn of_type(&self, ty: &Type, depth: usize) -> Vec<Data> {
        let Some(depth) = depth.checked_sub(1) else {
            return Vec::new();
        };
        let [current, baseline] = self.versions;
        match ty {
            Type::Int(ty) => {
                let mut integers = separation_grid(self.varied, current, baseline);
                integers.extend(SIGN_AND_WIDTH);
                let fitting = integers.into_iter().filter(|value| ty.holds(*value));
                fitting.map(|value| Data::Int(value, Some(*ty))).collect()
            }
            Type::Float(ty) => self.decimals(*ty),
            Type::Bool => vec![Data::Bool(false), Data::Bool(true)],
            Type::Char => self.characters(),
            Type::Duration => durations::examples(),
            Type::Text => {
                let texts = example_texts(self.varied, self.versions);
                texts.into_iter().map(Data::Text).collect()
            }
            Type::Option(part) => {
                let parts = self.of_type(part, depth).into_iter();
                let some = parts.map(|part| optional(Some(part)));
                std::iter::once(optional(None)).chain(some).collect()
            }
            Type::Result(parts) => {
                let [value, error] = &**parts;
                let made = |variant, parts: Vec<Data>| {
                    let parts = parts.into_iter();
                    parts.map(move |part| Data::Variant(variant, Some(Box::new(part))))
                };
                let failed = self.of_type(error, depth).into_iter().take(1);
                made("Err", failed.collect())
                    .chain(made("Ok", self.of_type(value, depth)))
                    .collect()
            }
            Type::List(part) => {
                // As many as for one input: they all stand in one list.
                let alone = Examples { varied: 1, ..*self };
                example_lists(part, &alone.of_type(part, depth))
            }
            Type::Tuple(parts) => {
                let parts = parts.iter().map(|part| self.of_type(part, depth));
                wholes(parts.collect(), Data::Tuple)
            }
            Type::Record(name) => {
                let Some(record) = self.context.record(name) else {
                    return Vec::new();
                };
                self.of_fields(&record, depth)
            }
            Type::Implementer(name) => {
                let records = self.context.implementers(name).into_iter();
                let types = records.map(|name| type_of_the_file(&name, self.context));
                types.flat_map(|ty| self.of_type(&ty, depth)).collect()
            }
            Type::Array(part, length) => {
                let part = self.of_type(part, depth);
                wholes(vec![part; *length], Data::Array)
            }
            Type::Enum(name) => {
                let variants = self.context.variants(name).unwrap_or_default();
                let variants = variants.iter();
                variants
                    .flat_map(|variant| self.of_fields(variant, depth))
                    .collect()
            }
            Type::Other => Vec::new(),
        }
    }

    fn of_fields(&self, record: &Record, depth: usize) -> Vec<Data> {
        if record.fields().is_empty() {
            return vec![Data::Record(record.shape(), Vec::new())];
        }
        let fields = record.fields().iter().map(|(_, ty)| {
            let ty = declared(ty, Some(record.shape().ty()), self.context);
            self.of_type(&ty.unwrap_or(Type::Other), depth)
        });
        let names = record.fields().iter().map(|(name, _)| name.clone());
        let names: Vec<String> = names.collect();
        wholes(fields.collect(), |values| {
            Data::Record(record.shape(), names.iter().cloned().zip(values).collect())
        })
    }

    /// Plain ones, among them one that rounds up and one below zero, and those
    /// that the versions spell.
    fn decimals(&self, ty: FloatType) -> Vec<Data> {
        let mut decimals = vec![1.5, -2.75];
        for literal in self.literals() {
            decimals.extend(match literal.kind() {
                ast::LiteralKind::FloatNumber(number) => decimals::spelled(&number),
                ast::LiteralKind::IntNumber(number) => (number.value().ok())
                    .and_then(|value| i32::try_from(value).ok())
                    .map(f64::from),
                _ => None,
            });
        }
        // Two thirds in every place: `floor`, `ceil`, `trunc` and `round` differ
        // however far the version scales the value first.
        decimals.extend([20.0 / 3.0, -20.0 / 3.0]);
        decimals.extend([3.0, 0.0, 10.0, 0.25, 100.0, -1.0]);
        let mut examples: Vec<Data> = Vec::new();
        for decimal in decimals {
            let decimal = decimals::literal(decimal, Some(ty));
            if examples.len() < self.most() && !examples.contains(&decimal) {
                examples.push(decimal);
            }
        }
        examples
    }

    /// Those that the versions spell, their other case, and plain ones.
    fn characters(&self) -> Vec<Data> {
        let mut characters = Vec::new();
        for literal in self.literals() {
            if let ast::LiteralKind::Char(spelled) = literal.kind()
                && let Ok(spelled) = spelled.value()
            {
                characters.extend([spelled, spelled.to_ascii_uppercase()]);
                characters.push(spelled.to_ascii_lowercase());
            }
        }
        characters.extend(['a', 'Z', '5', ' ', '\u{e9}', '-', '\0']);
        let mut examples: Vec<Data> = Vec::new();
        for character in characters {
            let character = Data::Char(character);
            if examples.len() < self.most() && !examples.contains(&character) {
                examples.push(character);
            }
        }
        examples
    }

    fn most(&self) -> usize {
        match self.varied {
            0 | 1 => 24,
            2 => 12,
            _ => 6,
        }
    }

    fn literals(&self) -> Vec<ast::Literal> {
        let mut literals = Vec::new();
        for version in self.versions {
            if let Some(parse) = parse_clean_source_file_memoized(version) {
                let nodes = parse.tree().syntax().descendants();
                literals.extend(nodes.filter_map(ast::Literal::cast));
            }
        }
        literals
    }
}

/// A few whole values from the values of each part.
fn wholes(parts: Vec<Vec<Data>>, whole: impl Fn(Vec<Data>) -> Data) -> Vec<Data> {
    if parts.is_empty() || parts.iter().any(Vec::is_empty) {
        return Vec::new();
    }
    let most = parts.iter().map(Vec::len).max().unwrap_or(0);
    let mut found = Vec::new();
    for at in 0..most.min(MAX_WHOLES) {
        // Each part goes through its values at another pace, and every second
        // one now and then from their end, so that two of one type are not
        // always alike or in one order.
        let chosen = parts.iter().enumerate();
        let chosen = chosen.filter_map(|(place, values)| {
            let steps = (at * (place + 1) + place) % values.len();
            if place % 2 == 1 && at % 2 == 1 {
                values.iter().rev().nth(steps).cloned()
            } else {
                values.get(steps).cloned()
            }
        });
        found.push(whole(chosen.collect()));
    }
    found
}

/// What `Default` gives for the type, when it derives the trait.
pub(super) fn default_value(ty: &Type, context: &Context<'_>) -> Option<Data> {
    example(ty, context, true, MAX_DEPTH)
}

/// A value of the type, with zero, `false` and `""` for its inputs: what
/// `Default` gives when every record in it derives the trait, as `derived`
/// asks.
fn example(ty: &Type, context: &Context<'_>, derived: bool, depth: usize) -> Option<Data> {
    let depth = depth.checked_sub(1)?;
    Some(match ty {
        Type::Int(ty) => Data::Int(0, Some(*ty)),
        Type::Float(ty) => decimals::literal(0.0, Some(*ty)),
        Type::Bool => Data::Bool(false),
        Type::Char => Data::Char('\0'),
        Type::Duration => Data::Duration(Duration::ZERO),
        Type::Text => Data::Text(String::new()),
        Type::Option(_) => optional(None),
        Type::List(_) => Data::Array(Vec::new()),
        Type::Tuple(parts) => {
            let parts = parts.iter();
            let parts = parts.map(|part| example(part, context, derived, depth));
            Data::Tuple(parts.collect::<Option<_>>()?)
        }
        Type::Record(name) => {
            let record = context
                .record(name)
                .filter(|record| !derived || record.derives_default())?;
            example_record(&record, context, derived, depth)?
        }
        // The first variant that ends: `Expr::Add` may hold two more.
        Type::Enum(name) => {
            let variants = context.variants(name)?.into_iter();
            variants
                .filter(|variant| !derived || variant.derives_default())
                .find_map(|variant| example_record(&variant, context, derived, depth))?
        }
        Type::Array(part, length) => {
            let part = example(part, context, derived, depth)?;
            (*length <= MAX_PARTS).then(|| Data::Array(vec![part; *length]))?
        }
        Type::Implementer(_) | Type::Result(_) | Type::Other => return None,
    })
}

fn example_record(
    record: &Record,
    context: &Context<'_>,
    derived: bool,
    depth: usize,
) -> Option<Data> {
    let fields = record.fields().iter().map(|(field, ty)| {
        let ty = declared(ty, Some(record.shape().ty()), context)?;
        Some((field.clone(), example(&ty, context, derived, depth)?))
    });
    Some(Data::Record(record.shape(), fields.collect::<Option<_>>()?))
}

/// Puts the chosen values into `value`, in the order of
/// [`Examples::add_inputs`].
fn fill<'i>(value: &mut Data, chosen: &mut impl Iterator<Item = Option<&'i Data>>) -> Option<()> {
    match value {
        Data::Record(shape, fields) if shape.variant_of.is_none() => {
            for (_, field) in fields {
                fill(field, chosen)?;
            }
        }
        Data::Tuple(parts) => {
            for part in parts {
                fill(part, chosen)?;
            }
        }
        value => {
            if let Some(chosen) = chosen.next()? {
                *value = chosen.clone();
            }
        }
    }
    Some(())
}
