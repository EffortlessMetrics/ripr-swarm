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
//!   the name in any scope without spelling a declaration, and its code
//!   holds no raw identifier and no letter with a second spelling
//!   (`folds_to_itself`), so no other spelling declares the name.
//!
//! #21740: a `const` that the test `fn` or its module brings in by an item
//! is read by Rust's item lookup instead, in any case of name (`{ use k::x;
//! assert_eq!(dbl(x), 4) }`), by [`scoped_import`]. It reads only an
//! unattributed literal integer const and keeps the name otherwise. A `use`
//! path that starts with a plain name needs edition 2018 or later.
//!
//! The literal is the const's value in the analyzed tree. A diff that also
//! retunes the const does not change the question asked of the owner's
//! change: with the const as it now is, would the test notice the owner's
//! old line.

use crate::analysis::RustIndex;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::TestSummary;
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode, SyntaxNode, ast,
    ast::{HasAttrs, HasModuleItem, HasName},
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

mod scoped_import;

/// `arguments` with each plain name replaced by the integer literal of the
/// `const` it names. A name the rules in the module documentation do not
/// settle is kept as it is.
pub(super) fn with_test_file_constants(
    test: &TestSummary,
    index: Option<&RustIndex>,
    arguments: Vec<String>,
) -> Vec<String> {
    if !arguments
        .iter()
        .any(|argument| is_plain_name(argument.trim()))
    {
        return arguments;
    }
    let Some(index) = index else {
        return arguments;
    };
    let Some(entry) = index.files().get(test.file.as_path()) else {
        return arguments;
    };
    if test.generated.is_some() {
        return arguments;
    }
    let reading = FileReading::of(
        &test.file,
        &entry.data().source,
        index.has_relative_imports(&test.file),
    );
    let Some(items) = reading.items.as_ref() else {
        return arguments;
    };
    let function = items.test_function(test);
    // Reading the scope walks the test `fn`; only a const-style name asks.
    let scope = std::cell::OnceCell::new();
    arguments
        .into_iter()
        .map(|argument| {
            let name = argument.trim();
            if !is_plain_name(name) {
                return argument;
            }
            let imported = function.and_then(|function| items.scoped.value(function, name));
            let test_file = || {
                if !is_constant_name(name) {
                    return None;
                }
                let scope = scope.get_or_init(|| items.test_scope(test)).as_ref()?;
                items.constant(scope, name)
            };
            imported.or_else(test_file).unwrap_or(argument)
        })
        .collect()
}

fn is_plain_name(text: &str) -> bool {
    text.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_')
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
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

/// What the rule needs to know of one test file, read once per file and
/// thread. Every asserted call of every test asks, so reading the file each
/// time made a large test file cost the square of its size.
struct FileReading {
    path: PathBuf,
    source: Arc<str>,
    relative_imports: bool,
    /// `None` when the file's text leaves every name open.
    items: Option<FileItems>,
}

struct FileItems {
    masked: String,
    /// Byte offset of each line's first character.
    line_starts: Vec<usize>,
    functions: HashMap<String, Vec<ast::Fn>>,
    /// Each const-style name with its declaration, or `None` when the file
    /// declares the name more than once.
    declarations: HashMap<String, Option<ast::Name>>,
    imports: Vec<String>,
    /// Each `mod` item list a test was read in, with whether it reads the
    /// file's items (see [`module_reads_file_items`]).
    modules: RefCell<HashMap<SyntaxNode, bool>>,
    /// What [`scoped_import`] has read of the file: each asserted call asks.
    scoped: scoped_import::Cache,
}

/// Test files kept per thread. One owner's tests sit in few files.
const MAX_FILE_READINGS: usize = 8;

thread_local! {
    static FILE_READINGS: RefCell<Vec<Rc<FileReading>>> = const { RefCell::new(Vec::new()) };
}

impl FileReading {
    fn of(path: &Path, source: &Arc<str>, relative_imports: bool) -> Rc<Self> {
        FILE_READINGS.with(|readings| {
            let mut readings = readings.borrow_mut();
            // The text and the edition decide: a long-lived process sees a
            // file or its manifest change.
            if let Some(hit) = readings.iter().find(|reading| {
                reading.path == path
                    && reading.source == *source
                    && reading.relative_imports == relative_imports
            }) {
                return Rc::clone(hit);
            }
            readings.retain(|reading| reading.path != path);
            if readings.len() >= MAX_FILE_READINGS {
                readings.remove(0);
            }
            let reading = Rc::new(Self {
                path: path.to_path_buf(),
                source: Arc::clone(source),
                relative_imports,
                items: FileItems::read(source, relative_imports),
            });
            readings.push(Rc::clone(&reading));
            reading
        })
    }
}

impl FileItems {
    fn read(source: &str, relative_imports: bool) -> Option<Self> {
        let masked = mask_comments_and_strings(source);
        // A raw identifier (`r#A`) or one that only normalizes to the name
        // (`\u{212A}` is `K`) declares the name without spelling it.
        if has_word(&masked, "macro_rules")
            || masked.contains("r#")
            || !masked.chars().all(crate::analysis::folds_to_itself)
        {
            return None;
        }
        let file = parse_clean_source_file(source)?.tree();
        let mut functions: HashMap<String, Vec<ast::Fn>> = HashMap::new();
        let mut declarations: HashMap<String, Option<ast::Name>> = HashMap::new();
        let mut imports = Vec::new();
        for node in file.syntax().descendants() {
            if let Some(name) = ast::Name::cast(node.clone()) {
                let text = name.text().to_string();
                if is_constant_name(&text) {
                    declarations
                        .entry(text)
                        .and_modify(|only| *only = None)
                        .or_insert(Some(name));
                }
            } else if let Some(function) = ast::Fn::cast(node.clone()) {
                if let Some(name) = function.name() {
                    functions
                        .entry(name.text().to_string())
                        .or_default()
                        .push(function);
                }
            } else if let Some(import) = ast::Use::cast(node) {
                imports.push(import.syntax().text().to_string());
            }
        }
        let line_starts = std::iter::once(0)
            .chain(source.match_indices('\n').map(|(at, _)| at + 1))
            .collect();
        Some(Self {
            masked,
            line_starts,
            functions,
            declarations,
            imports,
            modules: RefCell::new(HashMap::new()),
            scoped: scoped_import::Cache::new(relative_imports),
        })
    }

    /// The one-based line holding `offset`.
    fn line_of(&self, offset: usize) -> usize {
        self.line_starts.partition_point(|start| *start <= offset)
    }

    /// The one authored `fn` of the file that is `test`.
    fn test_function(&self, test: &TestSummary) -> Option<&ast::Fn> {
        let name = test.name.rsplit("::").next().unwrap_or(&test.name);
        let mut found = self.functions.get(name)?.iter().filter(|function| {
            let range = function.syntax().text_range();
            self.line_of(usize::from(range.start())) <= test.start_line
                && test.start_line <= self.line_of(usize::from(range.end()))
        });
        let function = found.next()?;
        found.next().is_none().then_some(function)
    }

    /// The scope of the test `fn`, or `None` when the test is not one whose
    /// own text leaves the file's names alone.
    fn test_scope(&self, test: &TestSummary) -> Option<TestScope> {
        let function = self.test_function(test)?;
        // An item written inside a macro argument is tokens, not a node.
        let range = function.syntax().text_range();
        let written = self
            .masked
            .get(usize::from(range.start())..usize::from(range.end()))?;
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
        if ast::SourceFile::can_cast(home.kind()) {
            return Some(TestScope {
                home,
                reads_file_items: false,
            });
        }
        let items = ast::ItemList::cast(home.clone())?;
        let module = ast::Module::cast(home.parent()?)?;
        if !ast::SourceFile::can_cast(module.syntax().parent()?.kind()) {
            return None;
        }
        let reads_file_items = *self
            .modules
            .borrow_mut()
            .entry(home.clone())
            .or_insert_with(|| module_reads_file_items(&module, &items));
        Some(TestScope {
            home,
            reads_file_items,
        })
    }

    fn constant(&self, scope: &TestScope, name: &str) -> Option<String> {
        let only = self.declarations.get(name)?.as_ref()?;
        let item = ast::Const::cast(only.syntax().parent()?)?;
        let holder = item.syntax().parent()?;
        let visible = holder == scope.home
            || (scope.reads_file_items && ast::SourceFile::can_cast(holder.kind()));
        if !visible || self.imports.iter().any(|import| has_word(import, name)) {
            return None;
        }
        literal_of(&item)
    }
}

/// The decimal literal of an unattributed `const NAME: <integer type> =
/// <literal>;` that fits its type.
fn literal_of(item: &ast::Const) -> Option<String> {
    if item.attrs().next().is_some() {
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

/// The scope a test `fn` is a direct item of.
struct TestScope {
    /// The file, or the item list of a direct `mod` of it.
    home: SyntaxNode,
    /// Whether `home` is a `mod` for which [`module_reads_file_items`] holds.
    reads_file_items: bool,
}

/// Whether a name `module` does not declare is the file's: the module's own
/// items include `use super::*;` and nothing in it can expand to an item.
fn module_reads_file_items(module: &ast::Module, items: &ast::ItemList) -> bool {
    let glob = items.items().any(|item| {
        let ast::Item::Use(import) = item else {
            return false;
        };
        let text: String = import
            .syntax()
            .text()
            .to_string()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect();
        text == "usesuper::*;"
    });
    glob && module_adds_no_item(module, items)
}

/// Whether nothing in `module` can expand to an item of it.
fn module_adds_no_item(module: &ast::Module, items: &ast::ItemList) -> bool {
    // A macro call outside every `fn` body can expand to an item of the
    // module, also from inside an `extern` block.
    let macros = items.syntax().descendants().any(|node| {
        ast::MacroCall::can_cast(node.kind())
            && !node
                .ancestors()
                .take_while(|above| above != items.syntax())
                .any(|above| ast::Fn::can_cast(above.kind()))
    });
    // A derive or attribute macro on the module or on anything in it can
    // expand to an item of the module as well.
    let generated = module
        .syntax()
        .descendants()
        .filter_map(ast::Attr::cast)
        .any(|attribute| !is_inert_attribute(&attribute));
    !macros && !generated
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
        let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
        !text[..at].chars().next_back().is_some_and(is_word)
            && !text[at + word.len()..].chars().next().is_some_and(is_word)
    })
}
