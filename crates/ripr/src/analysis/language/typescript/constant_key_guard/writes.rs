//! #23381: a changed method that writes another key of its constant.
//!
//! `code() { this.count = 2 }` changed beside `count` is seen by a test that
//! runs `codes.code()` and reads `codes.count`. Such a read is no read of
//! another key only.

use super::super::classifier::{
    balanced_close_offset, ts_mask_literals_and_comments, ts_mentions_identifier,
};
use super::super::related_tests::is_javascript_identifier_char;
use super::super::{TypeScriptOwner, TypeScriptTest, source_type_for};
use super::{ConstantKeyPath, PLAIN_MEMBERS, constant_object, member, object, static_key};
use oxc_ast::ast::{
    AssignmentExpression, AssignmentTarget, CallExpression, Expression, IdentifierReference,
    NewExpression, ObjectExpression, ObjectPropertyKind, SimpleAssignmentTarget,
    StaticMemberExpression, TaggedTemplateExpression, ThisExpression, UpdateExpression,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use std::path::Path;

/// The path to a changed key, with what its value writes.
#[derive(Debug)]
pub(crate) struct ConstantKey {
    path: ConstantKeyPath,
    /// The changed key of each level, outermost first.
    writes: Vec<(String, Writes)>,
}

impl ConstantKey {
    /// `None` where [`ConstantKeyPath::read`] finds no path.
    pub(crate) fn read(
        owner: &TypeScriptOwner,
        file: &Path,
        source: &str,
        line: usize,
    ) -> Option<Self> {
        let path = ConstantKeyPath::read(owner, file, source, line)?;
        let name = owner.name.clone();
        let writes =
            super::super::parse::parse_on_worker(file, source, move |file, source, allocator| {
                let parsed =
                    oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
                let object = constant_object(&parsed.program.body, &name)?;
                let start: usize = source
                    .split_inclusive('\n')
                    .take(line.checked_sub(1)?)
                    .map(str::len)
                    .sum();
                let end = start + source.split_inclusive('\n').nth(line - 1)?.len();
                let mut writes = Vec::new();
                read_writes(object, &(start..end), &name, &mut writes);
                Some(writes)
            })
            .ok()
            .flatten()?;
        Some(Self { path, writes })
    }

    /// Whether the asserted expression only reads keys that the change leaves
    /// alone. `may_run` answers whether the test can run the value of a key,
    /// which may then write another one.
    pub(crate) fn only_other_keys(
        &self,
        observed: &str,
        names: &[&str],
        may_run: &dyn Fn(&str) -> bool,
    ) -> bool {
        self.path.only_other_keys(observed, names) && !self.may_write(observed, names, may_run)
    }

    /// Whether the change can write the key that `observed` reads.
    fn may_write(&self, observed: &str, names: &[&str], may_run: &dyn Fn(&str) -> bool) -> bool {
        names.iter().any(|name| {
            observed.match_indices(name).any(|(at, _)| {
                let mut rest = &observed[at + name.len()..];
                if observed[..at].ends_with(is_javascript_identifier_char)
                    || rest.starts_with(is_javascript_identifier_char)
                {
                    return false;
                }
                for (changed, writes) in &self.writes {
                    let Some((key, after)) = member(rest) else {
                        return false;
                    };
                    if key != changed {
                        let plain =
                            PLAIN_MEMBERS.contains(&key) && after.trim_start().starts_with('(');
                        return !plain && writes.may_reach(key) && may_run(changed);
                    }
                    rest = after;
                }
                false
            })
        })
    }
}

/// What the value of the changed key writes, on each level that leads to the
/// changed line.
fn read_writes(
    literal: &ObjectExpression<'_>,
    changed: &std::ops::Range<usize>,
    constant: &str,
    writes: &mut Vec<(String, Writes)>,
) {
    let on_line = literal
        .properties
        .iter()
        .find_map(|property| match property {
            ObjectPropertyKind::ObjectProperty(property)
                if (property.span.start as usize) < changed.end
                    && (property.span.end as usize) > changed.start =>
            {
                Some(property)
            }
            _ => None,
        });
    let Some((property, key)) = on_line.and_then(|found| Some((found, static_key(&found.key)?)))
    else {
        return;
    };
    writes.push((key, written_state(&property.value, constant)));
    if let Some(inner) = object(&property.value)
        && (property.key.span().start as usize) < changed.start
    {
        read_writes(inner, changed, constant, writes);
    }
}

/// The state that code in the changed value writes: `code() { this.count = 2 }`.
#[derive(Debug, Default, PartialEq, Eq)]
enum Writes {
    #[default]
    Nothing,
    /// Only these keys of the object or of the constant.
    Keys(Vec<String>),
    /// Something this module cannot name.
    Unknown,
}

impl Writes {
    fn may_reach(&self, key: &str) -> bool {
        match self {
            Self::Nothing => false,
            Self::Keys(keys) => keys.iter().any(|written| written == key),
            Self::Unknown => true,
        }
    }
}

/// What the changed value's code can write: a key of `this` or of the constant
/// by a plain assignment or count, or something unknown when it writes another
/// target or hands `this`, the constant or a part of them to a call. A mutating
/// call on a shared value (`shared.push(1)`) is not read.
fn written_state(value: &Expression<'_>, constant: &str) -> Writes {
    struct Finder<'n> {
        constant: &'n str,
        calls: usize,
        keys: Vec<String>,
        unknown: bool,
    }
    impl Finder<'_> {
        /// The keys of a static member chain on `this` or the constant. A
        /// write to `codes.x.count` is one of `x` to the constant and one of
        /// `count` to the object under `x`.
        fn own_keys(&self, member: &StaticMemberExpression<'_>) -> Option<Vec<String>> {
            let mut keys = match member.object.get_inner_expression() {
                Expression::ThisExpression(_) => Vec::new(),
                Expression::Identifier(object) if object.name == self.constant => Vec::new(),
                Expression::StaticMemberExpression(inner) => self.own_keys(inner)?,
                _ => return None,
            };
            keys.push(member.property.name.to_string());
            Some(keys)
        }

        fn write(&mut self, keys: Option<Vec<String>>) {
            match keys {
                Some(keys) => self.keys.extend(keys),
                None => self.unknown = true,
            }
        }
    }
    impl<'a> Visit<'a> for Finder<'_> {
        fn visit_this_expression(&mut self, _: &ThisExpression) {
            self.unknown = true;
        }
        fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
            self.unknown |= identifier.name == self.constant;
        }
        fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
            // `this.count` alone reads a key; in a call it may be changed.
            if self.calls > 0 || self.own_keys(member).is_none() {
                walk::walk_static_member_expression(self, member);
            }
        }
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            self.calls += 1;
            walk::walk_call_expression(self, call);
            self.calls -= 1;
        }
        fn visit_new_expression(&mut self, call: &NewExpression<'a>) {
            self.calls += 1;
            walk::walk_new_expression(self, call);
            self.calls -= 1;
        }
        fn visit_tagged_template_expression(&mut self, call: &TaggedTemplateExpression<'a>) {
            self.calls += 1;
            walk::walk_tagged_template_expression(self, call);
            self.calls -= 1;
        }
        fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
            let key = match &update.argument {
                SimpleAssignmentTarget::StaticMemberExpression(member) => self.own_keys(member),
                _ => None,
            };
            self.write(key);
        }
        fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
            let key = match &assignment.left {
                AssignmentTarget::StaticMemberExpression(member) => self.own_keys(member),
                _ => None,
            };
            self.write(key);
            self.visit_expression(&assignment.right);
        }
    }
    let mut finder = Finder {
        constant,
        calls: 0,
        keys: Vec::new(),
        unknown: false,
    };
    finder.visit_expression(value);
    if finder.unknown {
        Writes::Unknown
    } else if finder.keys.is_empty() {
        Writes::Nothing
    } else {
        Writes::Keys(finder.keys)
    }
}

/// Whether the test can run the value of `key`: its body, or a hook or helper
/// of its file, spells the key or hands the constant on, or its body uses
/// another import of the project, which can do either.
pub(crate) fn test_may_run_key(test: &TypeScriptTest, names: &[&str], key: &str) -> bool {
    let body = test.reach_body_text.as_deref().unwrap_or(&test.body_text);
    let masked = ts_mask_literals_and_comments(body);
    let other_import = test.imports_in_file.iter().any(|import| {
        import.source.starts_with('.')
            && !names.contains(&import.local.as_str())
            && ts_mentions_identifier(&masked, &import.local)
    });
    let around = test
        .masked_file_text
        .first()
        .map(|file| without_tests(file))
        .unwrap_or_default();
    // A quoted key (`codes['code']`) counts in the body.
    other_import
        || ts_mentions_identifier(body, key)
        || ts_mentions_identifier(&around, key)
        || hands_on(&masked, names)
        || hands_on(&around, names)
}

/// The masked test file without its `it(..)` and `test(..)` calls.
fn without_tests(file: &str) -> String {
    let mut kept = String::new();
    let mut rest = file;
    while let Some((at, call)) = ["it(", "test("]
        .iter()
        .filter_map(|call| {
            rest.match_indices(call)
                .find(|(at, _)| {
                    !rest[..*at].ends_with(|ch| is_javascript_identifier_char(ch) || ch == '.')
                })
                .map(|(at, _)| (at, *call))
        })
        .min()
    {
        kept.push_str(&rest[..at]);
        let inside = &rest[at + call.len()..];
        rest = balanced_close_offset(inside).map_or("", |end| &inside[end..]);
    }
    kept.push_str(rest);
    kept
}

/// Whether masked `code` uses one of the names other than by a static member
/// read: `run(codes)`, `{ ...codes }`, `codes[key]`. An import or a `require`
/// binds the name only.
fn hands_on(code: &str, names: &[&str]) -> bool {
    names.iter().any(|name| {
        code.match_indices(name).any(|(at, _)| {
            let (before, rest) = (&code[..at], &code[at + name.len()..]);
            // `m.codes` is another object's; `...codes` is this one.
            let of_another = before.ends_with('.') && !before.ends_with("...");
            if of_another
                || before.ends_with(is_javascript_identifier_char)
                || rest.starts_with(is_javascript_identifier_char)
            {
                return false;
            }
            let rest = rest.trim_start();
            let read = rest.starts_with(['.', '!'])
                || rest.starts_with("?.")
                || rest
                    .strip_prefix('[')
                    .is_some_and(|key| key.trim_start().starts_with(['\'', '"']));
            let bound = rest.split_once('}').is_some_and(|(list, after)| {
                let after = after.trim_start();
                !list.contains(['(', ';', '{'])
                    && (after.starts_with("from")
                        || after.starts_with('=') && !after.starts_with("=="))
            });
            !read && !bound
        })
    })
}

#[cfg(test)]
mod tests;
