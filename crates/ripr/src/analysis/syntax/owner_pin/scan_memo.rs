//! #11738: per-scan answers for the two module-level readings every test
//! of a file asks again.
//!
//! [`owner_pin_assertions`](super::owner_pin_assertions) admits each test
//! function of a file in turn. For each, `#[test]` asks whether the
//! enclosing module rebinds the name `test`
//! ([`builtin_name_holds`](super::builtin_name_holds): every `use` and
//! `extern crate` of the module), and the item-context check reads the
//! attributes of every enclosing item, the source file included, by walking
//! all of that node's children. Both answers depend on the module node
//! alone, yet were recomputed per test: a file of N tests in one module
//! walked N items N times (8,000 tests in one file spent most of the
//! remaining run there).
//!
//! Within one scan both are functions of the syntax node (and the name), so
//! the scan keeps them here. As with
//! [`ExternCrateScan`](super::ExternCrateScan), the memo lives only while
//! the outermost [`ModuleScan`] guard on this thread does, and each entry
//! holds its node, which keeps that tree alive: a node of a later tree can
//! never compare equal to a stale entry through a reused address. Outside a
//! scan nothing is kept and every question is computed directly.

use ra_ap_syntax::{AstNode, SyntaxNode, ast};
use std::cell::RefCell;
use std::collections::HashMap;

/// One scan's answers.
#[derive(Default)]
struct ModuleAnswers {
    /// [`super::builtin_name_holds`] by (module node, name).
    builtin_names: HashMap<(SyntaxNode, String), bool>,
    /// [`super::imported_test::imported_test_path`] by module node (#23339).
    imported_tests: HashMap<SyntaxNode, Option<String>>,
    /// Per node, its child attributes whose test-build availability is not
    /// established as on, in child order.
    unsettled_attributes: HashMap<SyntaxNode, Vec<ast::Attr>>,
    /// Whether the scanned file's test target is built for the host by a
    /// plain `cargo test` (#17829). The builtin-name answers above depend
    /// on it, so a nested scan that disagrees turns it off and drops them.
    native_host_build: bool,
}

thread_local! {
    static MODULE_ANSWERS: RefCell<Option<ModuleAnswers>> = const { RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// Test-only: how many uncached module readings ran on this thread.
    pub(super) static MODULE_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Keeps this thread's module memo alive while held; the outermost guard
/// clears it on drop.
pub(super) struct ModuleScan {
    outermost: bool,
}

impl ModuleScan {
    /// `native_host_build`: whether a plain `cargo test` builds the scanned
    /// file's test target for the host
    /// (`native_host_items::is_native_host_test_build`).
    pub(super) fn enter(native_host_build: bool) -> Self {
        MODULE_ANSWERS.with(|answers| {
            let mut answers = answers.borrow_mut();
            let outermost = answers.is_none();
            match answers.as_mut() {
                None => {
                    *answers = Some(ModuleAnswers {
                        native_host_build,
                        ..ModuleAnswers::default()
                    });
                }
                Some(live) if live.native_host_build != native_host_build => {
                    live.native_host_build = false;
                    live.builtin_names.clear();
                }
                Some(_) => {}
            }
            Self { outermost }
        })
    }
}

impl Drop for ModuleScan {
    fn drop(&mut self) {
        if self.outermost {
            MODULE_ANSWERS.with(|answers| answers.borrow_mut().take());
        }
    }
}

#[cfg(test)]
pub(super) fn module_memo_is_live() -> bool {
    MODULE_ANSWERS.with(|answers| answers.borrow().is_some())
}

#[cfg(test)]
fn count_walk() {
    MODULE_WALKS.with(|walks| walks.set(walks.get() + 1));
}

/// Whether the live scan reads a file whose test target a plain `cargo test`
/// builds for the host (#17829). False outside a scan.
pub(super) fn native_host_build() -> bool {
    MODULE_ANSWERS.with(|answers| {
        answers
            .borrow()
            .as_ref()
            .is_some_and(|answers| answers.native_host_build)
    })
}

/// [`super::builtin_name_holds_uncached`], memoized within a scan.
pub(super) fn builtin_name_holds(name: &str, module: &SyntaxNode) -> bool {
    let key = (module.clone(), name.to_string());
    let known = MODULE_ANSWERS.with(|answers| {
        answers
            .borrow()
            .as_ref()
            .and_then(|answers| answers.builtin_names.get(&key).copied())
    });
    if let Some(known) = known {
        return known;
    }
    #[cfg(test)]
    count_walk();
    // Computed with no borrow held: the reading recurses into enclosing
    // modules through this function.
    let holds = super::builtin_name_holds_uncached(name, module);
    MODULE_ANSWERS.with(|answers| {
        if let Some(answers) = answers.borrow_mut().as_mut() {
            answers.builtin_names.insert(key, holds);
        }
    });
    holds
}

/// [`super::imported_test::imported_test_path_uncached`], memoized within a
/// scan: every attribute of every test of the module asks it.
pub(super) fn imported_test_path(module: &SyntaxNode) -> Option<String> {
    let known = MODULE_ANSWERS.with(|answers| {
        answers
            .borrow()
            .as_ref()
            .and_then(|answers| answers.imported_tests.get(module).cloned())
    });
    if let Some(known) = known {
        return known;
    }
    let path = super::imported_test::imported_test_path_uncached(module);
    MODULE_ANSWERS.with(|answers| {
        if let Some(answers) = answers.borrow_mut().as_mut() {
            answers.imported_tests.insert(module.clone(), path.clone());
        }
    });
    path
}

/// The first child attribute of `node` whose test-build availability is not
/// established as on (`attribute_test_build_availability != Some(true)`) and
/// that `refuses` accepts, in child order.
///
/// Within a scan the node's not-established-on attributes are read once and
/// kept; `refuses` (which may differ per call, e.g. by default features) is
/// applied to that ordered list. Outside a scan the children are searched
/// lazily, stopping at the first refusing attribute, exactly as before the
/// memo: a refused caller there pays no walk past its gate.
pub(super) fn first_refusing_attribute(
    node: &SyntaxNode,
    refuses: impl Fn(&ast::Attr) -> bool,
) -> Option<ast::Attr> {
    if !MODULE_ANSWERS.with(|answers| answers.borrow().is_some()) {
        return node
            .children()
            .filter_map(ast::Attr::cast)
            .find(|attr| unsettled(attr) && refuses(attr));
    }
    let known = MODULE_ANSWERS.with(|answers| {
        answers
            .borrow()
            .as_ref()
            .and_then(|answers| answers.unsettled_attributes.get(node).cloned())
    });
    let attributes = match known {
        Some(known) => known,
        None => {
            #[cfg(test)]
            count_walk();
            let attributes = unsettled_attributes_uncached(node);
            MODULE_ANSWERS.with(|answers| {
                if let Some(answers) = answers.borrow_mut().as_mut() {
                    answers
                        .unsettled_attributes
                        .insert(node.clone(), attributes.clone());
                }
            });
            attributes
        }
    };
    attributes.into_iter().find(|attr| refuses(attr))
}

fn unsettled(attr: &ast::Attr) -> bool {
    crate::analysis::facts::cfg_predicates::attribute_test_build_availability(
        &attr.syntax().text().to_string(),
    ) != Some(true)
}

fn unsettled_attributes_uncached(node: &SyntaxNode) -> Vec<ast::Attr> {
    node.children()
        .filter_map(ast::Attr::cast)
        .filter(unsettled)
        .collect()
}

#[cfg(test)]
mod tests;
