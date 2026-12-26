//! Python example files that no test uses (#21428).
//!
//! A project's `examples/` folder holds demo programs. Nothing imports them,
//! and most projects never test them, so a changed one is example code, as a
//! Cargo example is for Rust.
//!
//! The name alone is not enough. The folder must sit beside the project's
//! packaging file and not be a package. No test may lie in it or name it, no
//! settings, packaging or script entry may name it, no link may lead into it,
//! and no Python file outside may import the changed module, by the folder's
//! name or by the module's own (`shop.app` for `examples/x/src/shop/app.py`:
//! an installed package or a path entry gives it that name). A project that
//! does test its examples keeps the findings on them.
//!
//! The answer only hides findings, so whatever cannot be read keeps them.

use super::source_utils::is_test_file;
use crate::analysis::committed_source::read_source_bytes;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

mod imports;
mod settings;

use imports::{Import, imports};

const FOLDER: &str = "examples";

/// Files that mark the folder above `examples/` as a Python project.
const PACKAGING_FILES: [&str; 3] = ["pyproject.toml", "setup.py", "setup.cfg"];

/// Answers whether a changed file is example code. The workspace text is read
/// at most once, and each `examples/` folder and settings file is judged once.
pub(super) struct ExampleFiles<'a> {
    root: &'a Path,
    /// The text of every Python file of the workspace.
    sources: &'a HashMap<PathBuf, String>,
    /// The files of each folder that something uses; `None` when the whole
    /// folder counts as used.
    folders: BTreeMap<PathBuf, Option<BTreeSet<&'a Path>>>,
    texts: HashMap<&'a Path, TextUse>,
    /// Whether the settings files of a directory name the folder.
    settings: BTreeMap<PathBuf, bool>,
    /// Where the links beside the workspace's Python files lead.
    links: Option<Vec<PathBuf>>,
}

/// What one Python file says about example folders.
struct TextUse {
    names_the_folder: bool,
    imports: Vec<Import>,
}

impl<'a> ExampleFiles<'a> {
    pub(super) fn new(root: &'a Path, sources: &'a HashMap<PathBuf, String>) -> Self {
        Self {
            root,
            sources,
            folders: BTreeMap::new(),
            texts: HashMap::new(),
            settings: BTreeMap::new(),
            links: None,
        }
    }

    /// Whether `file` is example code that no test uses.
    pub(super) fn is_untested_example(&mut self, file: &Path) -> bool {
        // The outermost folder of that name: an example may hold its own.
        let Some(folder) = file
            .ancestors()
            .skip(1)
            .filter(|directory| directory.file_name() == Some(OsStr::new(FOLDER)))
            .last()
        else {
            return false;
        };
        if !self.sources.contains_key(file) {
            return false;
        }
        if !self.folders.contains_key(folder) {
            let used = self.used_files(folder);
            self.folders.insert(folder.to_path_buf(), used);
        }
        matches!(self.folders.get(folder), Some(Some(used)) if !used.contains(file))
    }

    /// The files of `folder` that something uses; `None` for all of them.
    fn used_files(&mut self, folder: &Path) -> Option<BTreeSet<&'a Path>> {
        let project = folder.parent().unwrap_or(Path::new(""));
        let packaged = PACKAGING_FILES.iter().any(|name| {
            matches!(
                read_source_bytes(self.root, &project.join(name)),
                Ok(Some(_))
            )
        });
        if !packaged || self.sources.contains_key(&folder.join("__init__.py")) {
            return None;
        }
        let sources = self.sources;
        let (inside, outside): (Vec<&'a Path>, Vec<&'a Path>) = sources
            .keys()
            .map(PathBuf::as_path)
            .partition(|path| path.starts_with(folder));
        if inside.iter().any(|path| is_test(path)) {
            return None;
        }
        let settings_folders: BTreeSet<&Path> = outside
            .iter()
            .filter(|path| is_test(path))
            .flat_map(|path| path.ancestors().skip(1))
            .chain(folder.ancestors().skip(1))
            .collect();
        if settings_folders
            .into_iter()
            .any(|directory| self.settings_name_the_folder(directory))
            || self.is_linked(folder)
        {
            return None;
        }
        // A runner told to collect other file names finds a test here too.
        if inside.iter().any(|path| {
            sources
                .get(*path)
                .is_some_and(|text| text.contains("def test"))
        }) {
            return None;
        }

        let modules = imports::ModuleIndex::new(folder, &inside);
        let mut used: BTreeSet<&'a Path> = BTreeSet::new();
        let mut unread: Vec<&'a Path> = Vec::new();
        for path in outside {
            let text = self.text_use(path);
            if text.names_the_folder {
                return None;
            }
            for import in &text.imports {
                // A relative import that finds its module outside is no use.
                if !import.is_found(sources) {
                    unread.extend(modules.reached(import));
                }
            }
        }
        // A doctest is a test, of what it imports too.
        unread.extend(
            inside
                .iter()
                .copied()
                .filter(|path| sources.get(*path).is_some_and(|text| text.contains(">>>"))),
        );
        while let Some(path) = unread.pop() {
            if used.insert(path) {
                for import in &self.text_use(path).imports {
                    unread.extend(modules.reached(import));
                }
            }
        }
        Some(used)
    }

    fn text_use(&mut self, path: &'a Path) -> &TextUse {
        let sources = self.sources;
        self.texts.entry(path).or_insert_with(|| {
            let text = sources.get(path).map(String::as_str).unwrap_or_default();
            let imports = imports(path, text);
            TextUse {
                names_the_folder: imports.iter().any(Import::names_the_folder)
                    || puts_the_folder_on_the_path(text)
                    || quotes_a_file_of_the_folder(text)
                    || (is_test(path) && names_the_folder(text))
                    || (path.file_name() == Some(OsStr::new("setup.py"))
                        && packaging_names_the_folder(text)),
                imports,
            }
        })
    }

    fn settings_name_the_folder(&mut self, directory: &Path) -> bool {
        if let Some(known) = self.settings.get(directory) {
            return *known;
        }
        let named = settings::FILES.iter().any(|name| {
            match read_source_bytes(self.root, &directory.join(name)) {
                Ok(None) => false,
                Ok(Some(bytes)) => {
                    settings::name_the_folder(name, &String::from_utf8_lossy(&bytes))
                }
                // Settings that exist but cannot be read may name it.
                Err(error) => error.kind() != std::io::ErrorKind::NotFound,
            }
        });
        self.settings.insert(directory.to_path_buf(), named);
        named
    }

    /// Whether a link beside the project's Python files leads into `folder`,
    /// or to a folder that holds it.
    fn is_linked(&mut self, folder: &Path) -> bool {
        let root = self.root;
        let sources = self.sources;
        let links = self.links.get_or_insert_with(|| {
            let directories: BTreeSet<&Path> = sources
                .keys()
                .flat_map(|path| path.ancestors().skip(1))
                .collect();
            directories
                .into_iter()
                .filter_map(|directory| std::fs::read_dir(root.join(directory)).ok())
                .flat_map(|entries| entries.filter_map(Result::ok))
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_symlink()))
                .filter_map(|entry| {
                    let own = entry
                        .path()
                        .parent()
                        .and_then(|at| at.canonicalize().ok())?;
                    let target = entry.path().canonicalize().ok()?;
                    // A link between two files of one example says nothing.
                    let within = own.ancestors().any(|at| {
                        at.file_name() == Some(OsStr::new(FOLDER)) && target.starts_with(at)
                    });
                    (!within).then_some(target)
                })
                .collect()
        });
        !links.is_empty()
            && root.join(folder).canonicalize().map_or(true, |folder| {
                links
                    .iter()
                    .any(|target| target.starts_with(&folder) || folder.starts_with(target))
            })
    }
}

fn is_test(path: &Path) -> bool {
    is_test_file(path) || path.file_name() == Some(OsStr::new("conftest.py"))
}

/// Whether a line puts the folder on Python's import path.
fn puts_the_folder_on_the_path(text: &str) -> bool {
    uses(text).any(|(before, after)| {
        let start = before.rsplit('\n').next().unwrap_or_default();
        let end = after.split('\n').next().unwrap_or_default();
        ["sys.path", "PYTHONPATH", "addsitedir"]
            .iter()
            .any(|way| start.contains(way) || end.contains(way))
    })
}

/// Whether a string is the name of a file or module in the folder, which a
/// helper may load. A string that is the folder alone may be a linter's list.
fn quotes_a_file_of_the_folder(text: &str) -> bool {
    uses(text).any(|(before, after)| {
        before.ends_with(['"', '\''])
            && after
                .strip_prefix(['/', '.'])
                .is_some_and(|rest| rest.starts_with(is_name_character))
    })
}

/// Whether a `setup.py` ships code from the folder. A list of what to leave
/// out does not, nor does an optional dependency set of that name.
fn packaging_names_the_folder(text: &str) -> bool {
    uses(text).any(|(before, after)| {
        let left_out = before
            .rfind("exclude")
            .is_some_and(|at| !before[at..].contains([']', ')']));
        !left_out
            && !after.starts_with("\":")
            && !after.starts_with("':")
            && is_a_name(before, after)
    })
}

/// Whether a test's text names the folder: in an import, as a path or pattern
/// (`examples/app.py`, `examples*`), as a module (`examples.app`, also one
/// built from parts), as a whole string or in a shell command. The word in a
/// sentence does not count.
fn names_the_folder(text: &str) -> bool {
    uses(text).any(|(before, after)| is_a_name(before, after))
}

fn is_a_name(before: &str, after: &str) -> bool {
    let opens = before.ends_with(['"', '\'']);
    let closes = |rest: &str| rest.starts_with(['"', '\'']);
    let path = after.starts_with(['/', '\\', '*']) || before.ends_with(['/', '\\']);
    let module = after.strip_prefix('.').is_some_and(|rest| {
        rest.starts_with(is_name_character)
            || rest.starts_with(['{', '%'])
            || (opens && closes(rest))
    });
    let command = before.ends_with("cd ")
        || before.ends_with('=')
            && before
                .rsplit(|at: char| at.is_whitespace() || at == '"' || at == '\'')
                .next()
                .is_some_and(|word| word.starts_with("--") || word == "PYTHONPATH=");
    (opens && closes(after)) || path || module || command
}

/// The text before and after each use of the folder's name as a whole word.
fn uses(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.match_indices(FOLDER)
        .map(|(start, word)| (&text[..start], &text[start + word.len()..]))
        .filter(|(before, after)| {
            !before.ends_with(is_name_character) && !after.starts_with(is_name_character)
        })
}

fn is_name_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

#[cfg(test)]
mod tests;
