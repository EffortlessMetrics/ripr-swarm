//! A deleted refresh can leave a derived-default boolean false. Establish the
//! initial state, the exact active update and a getter on that same instance.

use super::{
    EffectMethods, EffectStateCarrier, FunctionSummary, OracleFact, Probe, ProbeFamily, RustIndex,
    TestSummary, ident, split_signature, tokenize,
};
use crate::analysis::classify::{
    owner_pin::{self, OwnerPinSyntax},
    related_tests,
};
use crate::analysis::facts::FunctionContainer;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, ast,
    ast::{HasArgList, HasAttrs, HasModuleItem, HasName},
};
use std::collections::BTreeSet;

pub(in crate::analysis) struct BooleanRefresh {
    self_ty: String,
    getters: BTreeSet<String>,
    threshold: u32,
}

impl EffectStateCarrier<'_> {
    pub(in crate::analysis) fn boolean_refresh(
        &self,
        probe: &Probe,
        owner: &FunctionSummary,
        methods: &EffectMethods<'_>,
        syntax: &OwnerPinSyntax,
    ) -> Option<BooleanRefresh> {
        if probe.family != ProbeFamily::CallDeletion || self.written_fields.len() != 1 {
            return None;
        }
        let field = self.written_fields.first()?;
        let call = tokenize(&probe.expression);
        let refresh_name = ident(&call, 2)?;
        if call != tokenize(&format!("self.{refresh_name}()")) {
            return None;
        }
        let definitions = methods.for_type(&self.self_ty);
        if definitions.resolve(&owner.name)?.id != owner.id {
            return None;
        }
        let refresh = definitions.resolve(refresh_name)?;
        let in_same_impl_type = |method: &FunctionSummary| {
            matches!(&method.item.container, FunctionContainer::Inherent { self_ty } if self_ty == &self.self_ty)
                && related_tests::owner_impl_is_root_item_of(methods.index, method, &owner.file)
        };
        if !in_same_impl_type(owner) || !in_same_impl_type(refresh) {
            return None;
        }
        let (sig, update) = split_signature(refresh)?;
        let stock = ident(&update, 7)?;
        let limit = ident(&update, 9)?;
        if sig != tokenize(&format!("fn {refresh_name}(&mut self)"))
            || update != tokenize(&format!("{{ self.{field} = self.{stock} < {limit}; }}"))
        {
            return None;
        }
        let threshold = limit.parse::<u32>().ok()?;
        let (owner_sig, body) = split_signature(owner)?;
        let parameter = ident(&body, 6)?;
        let signature = format!("fn {}(&mut self, {parameter}: u32)", owner.name);
        if !(owner_sig == tokenize(&signature)
            || owner_sig == tokenize(&format!("pub {signature}")))
            || body
                != tokenize(&format!(
                    "{{ self.{stock} += {parameter}; self.{refresh_name}(); }}"
                ))
        {
            return None;
        }
        let index = methods.index;
        if !owner_pin::closed_dispatch::sources_closed(index, syntax)
            || !["u32", "bool"]
                .iter()
                .all(|ty| owner_pin::builtin_type_unshadowed(ty, index, syntax))
            || index
                .functions()
                .iter()
                .any(|f| f.name.trim_start_matches("r#") == "default")
        {
            return None;
        }
        let source = &index.files().get(&owner.file)?.source;
        let tree = parse_clean_source_file_memoized(source)?.tree();
        let mut structs = tree.items().filter_map(|item| match item {
            ast::Item::Struct(s) if s.name().is_some_and(|name| name.text() == self.self_ty) => {
                Some(s)
            }
            _ => None,
        });
        let (Some(record), None) = (structs.next(), structs.next()) else {
            return None;
        };
        let attrs: Vec<_> = record
            .attrs()
            .map(|attr| tokenize(&attr.syntax().text().to_string()))
            .collect();
        if attrs != [tokenize("#[derive(Default)]")] {
            return None;
        }
        let ast::FieldList::RecordFieldList(fields) = record.field_list()? else {
            return None;
        };
        let mut found_flag = false;
        let mut found_stock = false;
        for member in fields.fields() {
            let name = member.name()?;
            let ty = member.ty()?.syntax().text().to_string();
            // Extra fields must also have inert primitive defaults.
            if member.attrs().next().is_some() || !matches!(ty.as_str(), "bool" | "u32") {
                return None;
            }
            found_flag |= name.text() == field.as_str() && ty == "bool";
            found_stock |= name.text() == stock && ty == "u32";
        }
        if !found_flag || !found_stock {
            return None;
        }
        let getters = self
            .reader_methods
            .iter()
            .filter(|name| {
                definitions.resolve(name).is_some_and(|getter| {
                    let signature = format!("fn {name}(&self) -> bool");
                    in_same_impl_type(getter)
                        && split_signature(getter).is_some_and(|(sig, body)| {
                            (sig == tokenize(&signature)
                                || sig == tokenize(&format!("pub {signature}")))
                                && body == tokenize(&format!("{{ self.{field} }}"))
                        })
                })
            })
            .cloned()
            .collect::<BTreeSet<_>>();
        (!getters.is_empty()).then(|| BooleanRefresh {
            self_ty: self.self_ty.clone(),
            getters,
            threshold,
        })
    }
}

impl BooleanRefresh {
    pub(in crate::analysis) fn observes(
        &self,
        owner: &FunctionSummary,
        test: &TestSummary,
        assertion: &OracleFact,
        index: &RustIndex,
    ) -> bool {
        self.reads_changed_flag(owner, test, assertion, index) == Some(true)
    }

    fn reads_changed_flag(
        &self,
        owner: &FunctionSummary,
        test: &TestSummary,
        assertion: &OracleFact,
        index: &RustIndex,
    ) -> Option<bool> {
        let krate = related_tests::own_crate_qualifier(index, test, owner)?;
        let source = &index.files().get(&test.file)?.source;
        let tree = parse_clean_source_file_memoized(source)?.tree();
        let import = tokenize(&format!("use {krate}::{};", self.self_ty));
        let mut imported = false;
        let mut function = None;
        for item in tree.items() {
            match item {
                ast::Item::Use(item) if tokenize(&item.syntax().text().to_string()) == import => {
                    imported = true
                }
                ast::Item::Fn(f) if f.name().is_some_and(|n| n.text() == test.name) => {
                    if function.replace(f).is_some() {
                        return None;
                    }
                }
                ast::Item::Fn(_) => {}
                _ => return None,
            }
        }
        let function = function?;
        if !imported
            || test.generated.is_some()
            || function
                .attrs()
                .map(|a| tokenize(&a.syntax().text().to_string()))
                .collect::<Vec<_>>()
                != [tokenize("#[test]")]
        {
            return None;
        }
        let block = function.body()?;
        let mut macros = block
            .syntax()
            .descendants()
            .filter_map(ast::MacroCall::cast);
        let (Some(call), None) = (macros.next(), macros.next()) else {
            return None;
        };
        let start = usize::from(call.path()?.syntax().text_range().start());
        if source
            .get(..start)?
            .bytes()
            .filter(|&byte| byte == b'\n')
            .count()
            + 1
            != assertion.line
        {
            return None;
        }
        let path = call
            .path()?
            .syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect::<String>();
        let leaf = path.strip_prefix("::").unwrap_or(&path);
        let leaf = leaf
            .strip_prefix("std::")
            .or_else(|| leaf.strip_prefix("core::"))
            .unwrap_or(leaf);
        let args = super::super::owner_value_sink::macro_arguments(&call)?;
        let operand = match (leaf, args.as_slice()) {
            ("assert", [value]) => value,
            ("assert_eq", [value, literal]) if literal == "true" => value,
            ("assert_eq", [literal, value]) if literal == "true" => value,
            _ => return None,
        };
        let ast::Stmt::LetStmt(bound) = block.stmt_list()?.statements().next()? else {
            return None;
        };
        let ast::Pat::IdentPat(pattern) = bound.pat()? else {
            return None;
        };
        let name = pattern.name()?.text().to_string();
        if !self
            .getters
            .iter()
            .any(|getter| tokenize(operand) == tokenize(&format!("{name}.{getter}()")))
        {
            return None;
        }
        let update = block
            .syntax()
            .descendants()
            .filter_map(ast::MethodCallExpr::cast)
            .next()?;
        let args = update.arg_list()?;
        let value = args.args().next()?.syntax().text().to_string();
        let qty = value.parse::<u32>().ok()?;
        if qty >= self.threshold {
            return None;
        }
        // The direct call must run between initialization and observation.
        // Comparing the whole block also excludes aliases, writes, branches,
        // deferred calls, attributed statements and hoisted item bindings.
        let expected = format!(
            "{{ let mut {name} = {}::default(); {name}.{}({value}); {} ; }}",
            self.self_ty,
            owner.name,
            call.syntax().text()
        );
        Some(
            tokenize(&block.syntax().text().to_string()) == tokenize(&expected)
                && !call
                    .syntax()
                    .descendants()
                    .any(|node| ast::Attr::can_cast(node.kind())),
        )
    }
}
