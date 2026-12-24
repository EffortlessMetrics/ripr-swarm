//! #20188: an asserted owner call whose argument is an integer `const` of the
//! test's own file (`const A: u32 = 2; assert_eq!(price(A, A), 5)`) is the
//! same call as `price(2, 2)`. The equal-value reading folds literal
//! arguments only, so the const name used to leave the fold unread and the
//! finding `exposed` at an input that cannot tell the versions apart.
//!
//! Invisibility only: the resolved literal feeds the one reading that can
//! withhold credit, so a wrong resolution could withhold wrongly. The name is
//! therefore read only where the file's own text settles what it names:
//!
//! - the test is an authored `fn` found once in its file by name and line,
//!   as a direct item of the file or of a `mod` that is a direct item of it;
//! - the file declares the name exactly once, in any role (item, binding,
//!   parameter, variant, rename), and that one declaration is an
//!   unattributed `const NAME: <integer type> = <decimal literal>;` that
//!   fits its type;
//! - the const is a direct item of the scope holding the test `fn`, or a
//!   direct item of the file when that scope is a `mod` whose own items
//!   include `use super::*;`, no macro call outside a `fn` body, and no
//!   attribute but lint levels, `cfg`, test markers, documentation and
//!   derives of standard traits (a derive or attribute macro can add an
//!   item of the name to the module);
//! - no `use` in the file spells the name, the test `fn` holds no item of
//!   its own (a `use` or `const` in a block is found before the file's), not
//!   even as the tokens `const`, `static` or `use` inside a macro argument,
//!   and every macro it invokes is one of the standard assertion or
//!   formatting macros;
//! - the file defines no `macro_rules!` macro, which could put an item of
//!   the name in any scope without spelling a declaration, and its code is
//!   ASCII with no raw identifier, so no other spelling declares the name.
//!
//! The literal is the const's value in the analyzed tree. A diff that also
//! retunes the const does not change the question asked of the owner's
//! change: with the const as it now is, would the test notice the owner's
//! old line.

use crate::analysis::RustIndex;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::TestSummary;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode, ast,
    ast::{HasAttrs, HasModuleItem, HasName},
};

/// `arguments` with each plain const-style name replaced by the integer
/// literal the test file's one `const` of that name holds. A name the rule in
/// the module documentation does not settle is kept as it is.
pub(super) fn with_test_file_constants(
    test: &TestSummary,
    index: Option<&RustIndex>,
    arguments: Vec<String>,
) -> Vec<String> {
    if !arguments
        .iter()
        .any(|argument| is_constant_name(argument.trim()))
    {
        return arguments;
    }
    let Some(scope) = index.and_then(|index| TestScope::read(test, index)) else {
        return arguments;
    };
    arguments
        .into_iter()
        .map(|argument| {
            let name = argument.trim();
            if !is_constant_name(name) {
                return argument;
            }
            scope.constant(name).unwrap_or(argument)
        })
        .collect()
}

/// An identifier in const style: an upper-case letter first, then upper-case
/// letters, digits and underscores.
fn is_constant_name(text: &str) -> bool {
    text.starts_with(|first: char| first.is_ascii_uppercase())
        && text
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
}

/// Macros a test body may invoke beside the read: each expands to an
/// expression or a statement and declares no item.
const ITEM_FREE_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "dbg",
    "eprintln",
    "format",
    "matches",
    "panic",
    "println",
    "vec",
];

struct TestScope {
    file: ast::SourceFile,
    /// The node whose direct items include the test `fn`: the file, or the
    /// item list of a direct `mod` of it.
    home: SyntaxNode,
    /// Whether `home` is a `mod` that reads the file's items through
    /// `use super::*;` and holds no macro call of its own.
    reads_file_items: bool,
}

impl TestScope {
    fn read(test: &TestSummary, index: &RustIndex) -> Option<Self> {
        if test.generated.is_some() {
            return None;
        }
        let entry = index.files().get(test.file.as_path())?;
        let source: &str = &entry.data().source;
        let masked = mask_comments_and_strings(source);
        // A raw identifier (`r#A`) or one that only normalizes to the name
        // (`\u{212A}` is `K`) declares the name without spelling it.
        if has_word(&masked, "macro_rules") || masked.contains("r#") || !masked.is_ascii() {
            return None;
        }
        let file = parse_clean_source_file_memoized(source)?.tree();
        let line_of = |offset: usize| {
            source
                .get(..offset)
                .map_or(0, |prefix| prefix.matches('\n').count())
                + 1
        };
        let name = test.name.rsplit("::").next().unwrap_or(&test.name);
        let mut found = file
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter(|function| {
                let range = function.syntax().text_range();
                function
                    .name()
                    .is_some_and(|declared| declared.text() == name)
                    && line_of(usize::from(range.start())) <= test.start_line
                    && test.start_line <= line_of(usize::from(range.end()))
            });
        let function = found.next()?;
        if found.next().is_some() {
            return None;
        }
        // An item written inside a macro argument is tokens, not a node.
        let range = function.syntax().text_range();
        let written = masked.get(usize::from(range.start())..usize::from(range.end()))?;
        if ["const", "static", "use"]
            .iter()
            .any(|keyword| has_word(written, keyword))
        {
            return None;
        }
        for node in function.syntax().descendants().skip(1) {
            if let Some(call) = ast::MacroCall::cast(node.clone()) {
                let path = call.path()?.syntax().text().to_string();
                if !ITEM_FREE_MACROS.contains(&path.trim()) {
                    return None;
                }
            } else if ast::Item::can_cast(node.kind()) {
                return None;
            }
        }
        let home = function.syntax().parent()?;
        let reads_file_items = if ast::SourceFile::can_cast(home.kind()) {
            false
        } else {
            let items = ast::ItemList::cast(home.clone())?;
            let module = ast::Module::cast(home.parent()?)?;
            if !ast::SourceFile::can_cast(module.syntax().parent()?.kind()) {
                return None;
            }
            let mut glob = false;
            // A macro call outside every `fn` body can expand to an item of
            // the module, also from inside an `extern` block.
            let mut macros = items.syntax().descendants().any(|node| {
                ast::MacroCall::can_cast(node.kind())
                    && !node
                        .ancestors()
                        .take_while(|above| above != items.syntax())
                        .any(|above| ast::Fn::can_cast(above.kind()))
            });
            for item in items.items() {
                match item {
                    ast::Item::Use(import) => {
                        let text: String = import
                            .syntax()
                            .text()
                            .to_string()
                            .chars()
                            .filter(|ch| !ch.is_whitespace())
                            .collect();
                        glob |= text == "usesuper::*;";
                    }
                    ast::Item::MacroCall(_) => macros = true,
                    _ => {}
                }
            }
            // A derive or attribute macro on the module or on anything in it
            // can expand to an item of the module as well.
            let generated = module
                .syntax()
                .descendants()
                .filter_map(ast::Attr::cast)
                .any(|attribute| !is_inert_attribute(&attribute));
            glob && !macros && !generated
        };
        Some(Self {
            file,
            home,
            reads_file_items,
        })
    }

    fn constant(&self, name: &str) -> Option<String> {
        let mut declared = self
            .file
            .syntax()
            .descendants()
            .filter_map(ast::Name::cast)
            .filter(|declared| declared.text() == name);
        let only = declared.next()?;
        if declared.next().is_some() {
            return None;
        }
        let item = ast::Const::cast(only.syntax().parent()?)?;
        if item.attrs().next().is_some() {
            return None;
        }
        let scope = item.syntax().parent()?;
        let visible = scope == self.home
            || (self.reads_file_items && ast::SourceFile::can_cast(scope.kind()));
        if !visible {
            return None;
        }
        if self
            .file
            .syntax()
            .descendants()
            .filter_map(ast::Use::cast)
            .any(|import| has_word(&import.syntax().text().to_string(), name))
        {
            return None;
        }
        let (Some(ty), Some(ast::Expr::Literal(literal))) = (item.ty(), item.body()) else {
            return None;
        };
        let ty = ty.syntax().text().to_string();
        let ty = ty.trim();
        let max = integer_max(ty)?;
        let text = literal.syntax().text().to_string();
        let digits = text.strip_suffix(ty).unwrap_or(&text);
        let well_formed = digits.starts_with(|ch: char| ch.is_ascii_digit())
            && !digits.ends_with('_')
            && digits.chars().all(|ch| ch.is_ascii_digit() || ch == '_');
        if !well_formed {
            return None;
        }
        let digits: String = digits.chars().filter(|ch| *ch != '_').collect();
        let value: u128 = digits.parse().ok()?;
        (value <= max).then_some(digits)
    }
}

/// Whether `attribute` is one the compiler itself reads and that adds no
/// item: a lint level, `cfg`, a test marker, documentation, or a derive of
/// standard traits only.
fn is_inert_attribute(attribute: &ast::Attr) -> bool {
    let text: String = attribute
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    let Some(inner) = text
        .strip_prefix("#![")
        .or_else(|| text.strip_prefix("#["))
        .and_then(|rest| rest.strip_suffix(']'))
    else {
        return false;
    };
    if matches!(inner, "test" | "ignore" | "should_panic") {
        return true;
    }
    if let Some(traits) = inner
        .strip_prefix("derive(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return traits.split(',').all(|name| {
            matches!(
                name,
                "" | "Clone"
                    | "Copy"
                    | "Debug"
                    | "Default"
                    | "PartialEq"
                    | "Eq"
                    | "PartialOrd"
                    | "Ord"
                    | "Hash"
            )
        });
    }
    ["allow(", "expect(", "warn(", "deny(", "cfg(", "doc="]
        .iter()
        .any(|prefix| inner.starts_with(prefix))
}

/// The largest value of a primitive integer type whose width does not depend
/// on the target.
fn integer_max(ty: &str) -> Option<u128> {
    Some(match ty {
        "u8" => u128::from(u8::MAX),
        "u16" => u128::from(u16::MAX),
        "u32" => u128::from(u32::MAX),
        "u64" => u128::from(u64::MAX),
        "u128" => u128::MAX,
        "i8" => i8::MAX.unsigned_abs().into(),
        "i16" => i16::MAX.unsigned_abs().into(),
        "i32" => i32::MAX.unsigned_abs().into(),
        "i64" => i64::MAX.unsigned_abs().into(),
        "i128" => i128::MAX.unsigned_abs(),
        // The narrowest width Rust gives the pointer-sized types.
        "usize" => u128::from(u16::MAX),
        "isize" => i16::MAX.unsigned_abs().into(),
        _ => return None,
    })
}

fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
        !text[..at].chars().next_back().is_some_and(is_word)
            && !text[at + word.len()..].chars().next().is_some_and(is_word)
    })
}
