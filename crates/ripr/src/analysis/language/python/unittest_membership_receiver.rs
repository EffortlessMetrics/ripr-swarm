//! Resolve the two unittest membership methods on the concrete collected test class.
//! A mixin can supply the test body while TestCase supplies the assertion method.

use super::module_constants::{PythonModuleNames, class_scope_names};
use super::oracles::unittest_list::eligible_method;
use super::{PythonImport, PythonTest};
use rustpython_parser::ast::{self, Expr, Stmt};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub(super) struct StandardMembership {
    assert_in: bool,
    assert_not_in: bool,
}

impl StandardMembership {
    pub(super) fn is_empty(&self) -> bool {
        !self.assert_in && !self.assert_not_in
    }
    pub(super) fn for_class(
        class: &ast::StmtClassDef,
        imports: &[PythonImport],
        module: &PythonModuleNames<'_>,
    ) -> Self {
        if !class.keywords.is_empty() || !class.decorator_list.is_empty() {
            return Self::default();
        }
        // An unresolved base before TestCase could implement either method.
        // A later mixin, as in cachetools, cannot override TestCase's own methods.
        let alias = match class.bases.first() {
            Some(Expr::Name(name))
                if imports.iter().any(|import| {
                    import.alias == name.id.as_str()
                        && import.imported == "TestCase"
                        && matches!(import.source_module.as_str(), "unittest" | "unittest.case")
                }) =>
            {
                name.id.as_str()
            }
            Some(Expr::Attribute(attr)) if attr.attr.as_str() == "TestCase" => {
                let Expr::Name(name) = attr.value.as_ref() else {
                    return Self::default();
                };
                if !imports.iter().any(|import| {
                    import.alias == name.id.as_str()
                        && import.imported == "unittest"
                        && import.source_module.is_empty()
                }) {
                    return Self::default();
                }
                name.id.as_str()
            }
            _ => return Self::default(),
        };
        if !module.holds(alias) {
            return Self::default();
        }
        let Some(names) = class_scope_names(&class.body) else {
            return Self::default();
        };
        if names.iter().any(|name| name == "__getattribute__") {
            return Self::default();
        }
        Self {
            assert_in: !names.iter().any(|name| name == "assertIn"),
            assert_not_in: !names.iter().any(|name| name == "assertNotIn"),
        }
    }

    pub(super) fn for_method(
        self,
        args: &ast::Arguments,
        decorators: &[Expr],
        body: &[Stmt],
        body_text: &str,
    ) -> Self {
        if self.is_empty()
            || !(body_text.contains("assertIn") || body_text.contains("assertNotIn"))
            || !eligible_method(args, decorators)
            || class_scope_names(body).is_none_or(|names| names.iter().any(|name| name == "self"))
        {
            return Self::default();
        }
        self
    }
}

impl PythonTest {
    pub(super) fn has_standard_membership_assertion(&self, method: &str) -> bool {
        let inherited = match method {
            "assertIn" => self.standard_membership.assert_in,
            "assertNotIn" => self.standard_membership.assert_not_in,
            _ => false,
        };
        inherited
            && !self.constant_rebinding.opaque
            && !self.constant_rebinding.assigns_attribute(method)
            && !self.constant_rebinding.assigns_attribute("TestCase")
            && !self
                .constant_rebinding
                .assigns_attribute("__getattribute__")
    }
}

#[cfg(test)]
mod tests;
