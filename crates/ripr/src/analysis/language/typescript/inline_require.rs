//! A test's inline `require("<literal>").member` read as a namespace import
//! (#17557).
//!
//! Jest suites that call `jest.resetModules()` load the module under test
//! again inside each test: `expect(require('../utils').hasLocalConfig(null))`.
//! The test-file import reader only sees file-level bindings, so the test read
//! as "0 related tests" and the finding as `no_static_path`, while the same
//! test written with a file-level `const utils = require('../utils')` linked.
//!
//! Like the assertion-helper pass, this rewrites the file's source and lets the
//! unchanged extractor run on it. Each inline `require("<literal>")` that is
//! the object of a static member read inside a function body becomes a
//! file-level namespace binding: the call is replaced by a `required_<name>`
//! local, and `const required_<name> = require("<literal>");` lines are
//! appended after the file's last line. No existing line number moves, and the
//! text before the first rewrite is unchanged, so call-site offsets there keep
//! their meaning. Appending is also faithful at run time: a test callback runs
//! after the module body has finished, so the binding is initialised by then.
//!
//! The pass only adds a link. The rewritten member call goes through the
//! ordinary namespace-import matching and oracle admission, so it is no
//! stronger than the file-level spelling. It stays out of the way when:
//!
//! - the file binds its own `require` anywhere, or assigns to the existing
//!   `require` binding (`require = () => fake`, `({ require } = o)`,
//!   `require++`), or references the CommonJS wrapper's `arguments`, so
//!   it may not be Node's loader;
//! - the file uses `eval`, `with` or `\u` escapes, or starts with `#!`;
//! - the call is at module level (the existing `const f = require(..).f`
//!   reading owns those), has a non-literal or extra argument, is optional,
//!   spans more than one line, or reads `.default` or a computed member.

use super::tests_extract::{byte_preserving_code_mask, file_is_opaque};
use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, AssignmentTargetPropertyIdentifier, BindingIdentifier,
    Expression, Function, IdentifierReference, Program, SimpleAssignmentTarget,
    StaticMemberExpression,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeFlags;
use std::collections::{BTreeMap, BTreeSet};

/// Prefix of every introduced binding.
const ALIAS_PREFIX: &str = "required_";

/// The source with each qualifying inline `require(...)` replaced by a
/// file-level binding, or `None` when nothing qualifies.
pub(crate) fn hoist_inline_requires(program: &Program<'_>, source: &str) -> Option<String> {
    if source.starts_with("#!") || source.contains("\\u") {
        return None;
    }
    let code = byte_preserving_code_mask(source)?;
    if code.len() != source.len() || file_is_opaque(&code) {
        return None;
    }
    let mut finder = Finder::default();
    finder.visit_program(program);
    if finder.binds_require {
        return None;
    }
    // A call spread over several lines would lose its line breaks in the
    // one-line rewrite and move every later line (#17719); keep it as is.
    finder.sites.retain(|site| {
        source
            .get(site.call.clone())
            .is_some_and(|call| !call.contains('\n'))
    });
    if finder.sites.is_empty() {
        return None;
    }
    // One binding per distinct specifier text, named after its last segment
    // and kept clear of every name the file already uses.
    let mut aliases: BTreeMap<&str, String> = BTreeMap::new();
    let mut taken: BTreeSet<String> = finder.names.clone();
    let mut ordered: Vec<(&str, String)> = Vec::new();
    for site in &finder.sites {
        let specifier = source.get(site.argument.clone())?;
        if aliases.contains_key(specifier) {
            continue;
        }
        let alias = unique_alias(&site.module, &mut taken);
        aliases.insert(specifier, alias.clone());
        ordered.push((specifier, alias));
    }
    let mut rewritten = source.to_string();
    let mut sites: Vec<&Site> = finder.sites.iter().collect();
    sites.sort_by_key(|site| std::cmp::Reverse(site.call.start));
    for site in sites {
        let specifier = source.get(site.argument.clone())?;
        let alias = aliases.get(specifier)?;
        rewritten.replace_range(site.call.clone(), alias);
    }
    if !rewritten.ends_with('\n') {
        rewritten.push('\n');
    }
    for (specifier, alias) in ordered {
        rewritten.push_str(&format!("const {alias} = require({specifier});\n"));
    }
    Some(rewritten)
}

/// `required_<last path segment>`, made a valid identifier and unique.
fn unique_alias(module: &str, taken: &mut BTreeSet<String>) -> String {
    let segment = module
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    let stem = segment.split('.').next().unwrap_or_default();
    let mut base: String = stem
        .chars()
        .map(|c| {
            if crate::analysis::is_name_letter(c) || c == '_' || c == '$' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if base.is_empty() || base.chars().all(|c| c == '_') {
        base = "module".to_string();
    }
    let base = format!("{ALIAS_PREFIX}{base}");
    let mut alias = base.clone();
    let mut n = 2usize;
    while taken.contains(&alias) {
        alias = format!("{base}_{n}");
        n += 1;
    }
    taken.insert(alias.clone());
    alias
}

/// `true` when the file binds or writes the CommonJS `require` identifier
/// anywhere (a declaration, parameter or destructured name `require`, an
/// assignment to it, or a top-level read of `arguments`, which can replace
/// the module wrapper's `require` in sloppy mode). A literal
/// `require("...")` in such a file may call a local fixture loader instead
/// of the module system, so a relation that trusts the call's specifier
/// refuses (#6940 review). `createRequire` bindings count too; that only
/// withholds.
pub(crate) fn file_binds_require(program: &Program<'_>) -> bool {
    let mut finder = Finder::default();
    finder.visit_program(program);
    finder.binds_require
}

struct Site {
    /// Byte range of the whole `require("...")` call.
    call: std::ops::Range<usize>,
    /// Byte range of the string-literal argument, quotes included.
    argument: std::ops::Range<usize>,
    /// The specifier's value.
    module: String,
}

#[derive(Default)]
struct Finder {
    function_depth: usize,
    arrow_depth: usize,
    binds_require: bool,
    names: BTreeSet<String>,
    sites: Vec<Site>,
}

impl<'a> Visit<'a> for Finder {
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.function_depth += 1;
        walk::walk_function(self, function, flags);
        self.function_depth -= 1;
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.arrow_depth += 1;
        walk::walk_arrow_function_expression(self, arrow);
        self.arrow_depth -= 1;
    }

    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        if id.name == "require" {
            self.binds_require = true;
        }
        self.names.insert(id.name.to_string());
    }

    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        // In sloppy CommonJS, writing an arguments slot can replace the
        // wrapper's require parameter. An arrow inherits arguments. Even a
        // read can pass the object to another function that writes it (#18725).
        if self.function_depth == 0 && id.name == "arguments" {
            self.binds_require = true;
        }
        self.names.insert(id.name.to_string());
    }

    // A CommonJS module's `require` is an assignable binding: after
    // `require = () => fake`, an inline `require('../utils')` returns the
    // replacement (#17704 review).
    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = target
            && id.name == "require"
        {
            self.binds_require = true;
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        property: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        if property.binding.name == "require" {
            self.binds_require = true;
        }
        walk::walk_assignment_target_property_identifier(self, property);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if (self.function_depth > 0 || self.arrow_depth > 0)
            && !member.optional
            && member.property.name != "default"
            && let Some(site) = require_site(&member.object)
        {
            self.sites.push(site);
        }
        walk::walk_static_member_expression(self, member);
    }
}

/// A plain `require("<literal>")` call with exactly that one argument.
fn require_site(expression: &Expression<'_>) -> Option<Site> {
    let Expression::CallExpression(call) = expression else {
        return None;
    };
    if call.optional || call.type_arguments.is_some() || call.arguments.len() != 1 {
        return None;
    }
    let Expression::Identifier(callee) = &call.callee else {
        return None;
    };
    if callee.name != "require" {
        return None;
    }
    let Argument::StringLiteral(literal) = &call.arguments[0] else {
        return None;
    };
    let span = call.span();
    let argument = literal.span;
    Some(Site {
        call: span.start as usize..span.end as usize,
        argument: argument.start as usize..argument.end as usize,
        module: literal.value.to_string(),
    })
}
