//! A direct record literal supplies one field to the canonical arm selector.
//! No local alias, field write, helper result, coercion or computed input is
//! resolved here. Those require the existing value/binding authority.

use super::is_identifier;
#[cfg(feature = "lang-rust")]
use super::literal_value;

#[derive(Clone, Debug)]
pub(super) struct FieldSelector {
    field: String,
    record_type: String,
    owner_body: String,
    original_pattern_admitted: bool,
    admitted: bool,
}

impl FieldSelector {
    pub(super) fn new(field: &str, record_type: &str, owner_body: &str) -> Option<Self> {
        (is_identifier(field) && is_identifier(record_type)).then(|| Self {
            field: field.to_string(),
            record_type: record_type.to_string(),
            owner_body: owner_body.to_string(),
            original_pattern_admitted: true,
            admitted: false,
        })
    }

    /// The canonical matcher intentionally has a wider historical pattern
    /// grammar. This field slice accepts only prelude Option constructors;
    /// a qualified constant named `None` is not that unit variant.
    fn supported_pattern(pattern: &str) -> bool {
        super::top_level_alternatives(pattern).is_some_and(|alternatives| {
            alternatives.into_iter().all(|pattern| {
                pattern == "None"
                    || pattern == "_"
                    || super::variant_parts(pattern).is_some_and(|parts| {
                        parts.qualifier.is_none()
                            && parts.name == "Some"
                            && parts.payload.is_some_and(super::payload_is_irrefutable)
                    })
            })
        })
    }

    pub(super) fn require_original_pattern(&mut self, pattern: &str) {
        self.original_pattern_admitted &= Self::supported_pattern(pattern);
    }

    /// The record and standard Option constructors must have one unambiguous
    /// meaning in the same source file as every related test. This bounded
    /// shape deliberately does not resolve imported records or aliases.
    #[cfg(feature = "lang-rust")]
    pub(super) fn admit_source(&mut self, source: &str) {
        use ra_ap_syntax::{
            AstNode,
            ast::{self, HasAttrs, HasGenericParams, HasName},
        };
        self.admitted = false;
        let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
            return;
        };
        let tree = parse.tree();
        // Reuse the existing value-binding authority, including raw names,
        // prelude-pattern distinctions and opaque glob refusal (#7712).
        if ["Some", "None"]
            .into_iter()
            .any(|name| crate::analysis::syntax::source_binds_value_name(source, name))
        {
            return;
        }
        if !self.original_pattern_admitted {
            return;
        }
        // Bind this source declaration to the owner the selector established,
        // rather than retaining admission across a changed owner body.
        let functions = tree
            .syntax()
            .children()
            .filter_map(ast::Fn::cast)
            .filter(|function| {
                function.syntax().text().to_string().trim() == self.owner_body.trim()
            })
            .collect::<Vec<_>>();
        let [function] = functions.as_slice() else {
            return;
        };
        let Some(ast::Expr::MatchExpr(matched)) = function.body().and_then(|body| body.tail_expr())
        else {
            return;
        };
        let Some(arms) = matched.match_arm_list() else {
            return;
        };
        if arms.arms().any(|arm| {
            arm.pat().is_none_or(|pattern| {
                !Self::supported_pattern(&pattern.syntax().text().to_string())
            })
        }) {
            return;
        }
        // A declaration or import can replace a prelude constructor/type. A
        // module-level macro may introduce an unread declaration too.
        if tree.syntax().descendants().any(|node| {
            ast::Name::cast(node.clone()).is_some_and(|name| {
                (name.text().strip_prefix("r#").unwrap_or(name.text()) == self.record_type
                    && !name
                        .syntax()
                        .parent()
                        .is_some_and(|parent| ast::Struct::can_cast(parent.kind())))
                    || matches!(
                        name.text().strip_prefix("r#").unwrap_or(name.text()),
                        "Option"
                            | "std"
                            | "core"
                            | "u64"
                            | "u128"
                            | "Debug"
                            | "Clone"
                            | "Copy"
                            | "PartialEq"
                            | "Eq"
                    )
            }) || ast::NameRef::cast(node.clone()).is_some_and(|name| {
                name.text().strip_prefix("r#").is_some_and(|plain| {
                    plain == self.record_type
                        || matches!(
                            plain,
                            "Option"
                                | "std"
                                | "core"
                                | "u64"
                                | "u128"
                                | "Debug"
                                | "Clone"
                                | "Copy"
                                | "PartialEq"
                                | "Eq"
                        )
                })
            }) || ast::MacroRules::can_cast(node.kind())
                || ast::MacroCall::cast(node.clone()).is_some_and(|call| {
                    if !node.ancestors().any(|p| ast::Fn::can_cast(p.kind())) {
                        return true;
                    }
                    // An opaque statement expansion can introduce caller-visible
                    // bindings such as `const None = Some(1001)`. Expression
                    // expansions cannot introduce bindings into the caller scope.
                    if !crate::analysis::syntax::macro_call_is_statement(&call) {
                        return false;
                    }
                    let path = call.path().map(|path| path.syntax().text().to_string());
                    path.as_deref().is_none_or(|name| {
                        !crate::analysis::syntax::TRUSTED_MACRO_NAMES.contains(&name)
                            || crate::analysis::syntax::source_binds_value_name(source, name)
                    })
                })
        }) {
            return;
        }
        // Unknown attributes can expand unread bindings. Admit only the
        // built-in shapes used by this slice; imported derive names above
        // are refused just like shadowed constructors.
        if tree
            .syntax()
            .descendants()
            .filter_map(ast::Attr::cast)
            .any(|attr| {
                let text = attr
                    .syntax()
                    .text()
                    .to_string()
                    .chars()
                    .filter(|ch| !ch.is_whitespace())
                    .collect::<String>();
                if let Some(names) = text
                    .strip_prefix("#[derive(")
                    .and_then(|s| s.strip_suffix(")]"))
                {
                    return !names
                        .split(',')
                        .filter(|name| !name.is_empty())
                        .all(|name| {
                            matches!(name, "Debug" | "Clone" | "Copy" | "PartialEq" | "Eq")
                        });
                }
                !(text == "#[test]"
                    || text.starts_with("#[cfg(")
                    || text.starts_with("#![cfg(")
                    || ["allow", "warn", "deny", "forbid"].iter().any(|lint| {
                        text.starts_with(&format!("#[{lint}("))
                            || text.starts_with(&format!("#![{lint}("))
                    }))
            })
        {
            return;
        }
        if super::flattened_use_paths(source).iter().any(|import| {
            let leaf = import.path.rsplit("::").next().unwrap_or_default();
            let bound = import.alias.as_deref().unwrap_or(leaf);
            let bound = bound.strip_prefix("r#").unwrap_or(bound);
            matches!(
                bound,
                "Option"
                    | "std"
                    | "core"
                    | "u64"
                    | "u128"
                    | "Debug"
                    | "Clone"
                    | "Copy"
                    | "PartialEq"
                    | "Eq"
            ) || bound == self.record_type
                || (leaf == "*" && import.path != "super::*")
        }) {
            return;
        }
        // A root-level super glob imports an unread file; an inline test
        // module's super glob imports this already checked file.
        if tree
            .syntax()
            .descendants()
            .any(|node| super::parent_glob_outside_this_file(&node))
        {
            return;
        }
        let records = tree
            .syntax()
            .descendants()
            .filter_map(ast::Struct::cast)
            .filter(|record| {
                record
                    .name()
                    .is_some_and(|name| name.text() == self.record_type)
            })
            .collect::<Vec<_>>();
        let [record] = records.as_slice() else { return };
        if record.syntax().parent().as_ref() != Some(tree.syntax())
            || record.generic_param_list().is_some()
            || record
                .attrs()
                .any(|attr| !attr.syntax().text().to_string().starts_with("#[derive("))
        {
            return;
        }
        let Some(ast::FieldList::RecordFieldList(fields)) = record.field_list() else {
            return;
        };
        let selected = fields
            .fields()
            .filter(|field| field.name().is_some_and(|name| name.text() == self.field))
            .collect::<Vec<_>>();
        let [selected] = selected.as_slice() else {
            return;
        };
        if selected.attrs().next().is_some() {
            return;
        }
        let Some(ty) = selected.ty() else { return };
        let ty = ty
            .syntax()
            .text()
            .to_string()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>();
        self.admitted = matches!(ty.as_str(), "Option<u64>" | "Option<u128>");
    }

    #[cfg(not(feature = "lang-rust"))]
    pub(super) fn admit_source(&mut self, _source: &str) {}

    pub(super) fn source_is_admitted(&self) -> bool {
        self.admitted
    }

    /// Return a slice of this exact call's field initializer, preserving its
    /// constructor. Other fields and expected/diagnostic values cannot supply
    /// the selector.
    #[cfg(feature = "lang-rust")]
    pub(super) fn project<'a>(&self, input: &'a str) -> Option<&'a str> {
        use ra_ap_syntax::{
            AstNode,
            ast::{self, HasAttrs},
        };
        if !self.admitted {
            return None;
        }
        let prefix = "fn f() { let _ = ";
        let source = format!("{prefix}{input}; }}");
        let parse = crate::analysis::syntax::parse_clean_source_file(&source)?;
        let tree = parse.tree();
        let binding = tree.syntax().descendants().find_map(ast::LetStmt::cast)?;
        let ast::Expr::RefExpr(borrow) = binding.initializer()? else {
            return None;
        };
        if borrow.mut_token().is_some() {
            return None;
        }
        let ast::Expr::RecordExpr(record) = borrow.expr()? else {
            return None;
        };
        if record.path()?.syntax().text().to_string() != self.record_type {
            return None;
        }
        let fields = record.record_expr_field_list()?;
        if fields.dotdot_token().is_some() {
            return None;
        }
        let mut selected = None;
        let mut seen = std::collections::BTreeSet::new();
        for field in fields.fields() {
            let name = field.name_ref()?.text().to_string();
            if !seen.insert(name.clone())
                || field.colon_token().is_none()
                || field.attrs().next().is_some()
            {
                return None;
            }
            let expression = field.expr()?;
            let range = expression.syntax().text_range();
            let start = usize::from(range.start()).checked_sub(prefix.len())?;
            let end = usize::from(range.end()).checked_sub(prefix.len())?;
            let value = input.get(start..end)?;
            let closed = value == "None"
                || value
                    .strip_prefix("Some(")
                    .and_then(|v| v.strip_suffix(')'))
                    .is_some_and(|payload| literal_value(payload).is_some())
                || literal_value(value).is_some();
            if !closed {
                return None;
            }
            if name == self.field {
                if !(value == "None" || value.strip_prefix("Some(").and_then(|v| v.strip_suffix(')'))
                    .is_some_and(|payload| matches!(literal_value(payload), Some(super::LiteralValue::Int(value)) if value >= 0))) {
                    return None;
                }
                selected = Some(value);
            }
        }
        selected
    }

    #[cfg(not(feature = "lang-rust"))]
    pub(super) fn project<'a>(&self, _input: &'a str) -> Option<&'a str> {
        None
    }
}

#[cfg(all(test, feature = "lang-rust"))]
mod tests;

#[cfg(all(test, feature = "lang-rust"))]
mod pattern_currentness_tests;
