//! Functions that a test calls through a name it holds as text (#23658).
//!
//! ```js
//! // test/testFunctions.js
//! assert(validator[options.validator](...args));
//! // test/validators.test.js
//! test({ validator: 'isEmail', valid: [..] });
//! ```
//!
//! No code names the function, so the walk ends at the object that holds it.
//! When a test file, or a file that it imports, takes a computed member of that
//! object and the test file has the member's name as a text of its own, a test
//! may run the function. Which one is not read, so this only says that ripr
//! cannot tell.

use super::super::discovery::is_test_file;
use super::super::paths::normalized_path;
use super::{ASSERTS, CallerReach, CallerReachIndex, DEFAULT, ERRORS, Importer, Link, Place};
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

/// The names of which `program` takes a member that is computed: `x[name]`.
pub(super) fn computed_objects(program: &Program<'_>) -> BTreeSet<String> {
    let mut reader = Reader::default();
    reader.visit_program(program);
    reader.0
}

#[derive(Default)]
struct Reader(BTreeSet<String>);

impl<'a> Visit<'a> for Reader {
    fn visit_computed_member_expression(&mut self, member: &ComputedMemberExpression<'a>) {
        let known = matches!(
            member.expression.get_inner_expression(),
            Expression::StringLiteral(_) | Expression::NumericLiteral(_)
        );
        if !known && let Expression::Identifier(object) = member.object.get_inner_expression() {
            self.0.insert(object.name.to_string());
        }
        walk::walk_computed_member_expression(self, member);
    }
}

impl CallerReachIndex<'_> {
    /// A test file that may call one of `seen`, the places that lead to the
    /// changed function, by its name.
    pub(super) fn called_by_name(
        &self,
        seen: &HashMap<Place, Option<Place>>,
    ) -> Option<CallerReach> {
        let mut places: Vec<&Place> = seen.keys().filter(|place| place.exported).collect();
        places.sort_by_key(|place| (&place.module, &place.name, &place.member));
        for place in places {
            let (key, object) = match &place.member {
                // `validator[name]` of `export default { isEmail }`
                Some(member) => (member, Some(place.name.as_str())),
                // `lib[name]` of `import * as lib`
                None if place.name != DEFAULT => (&place.name, None),
                None => continue,
            };
            let links = self.links(&place.module)?;
            let named = object.and_then(|object| links.named.get(object));
            let whole = object.is_none() || self.is_commonjs(place) && object == Some(DEFAULT);
            let importers = named.into_iter().flatten();
            for importer in importers.chain(links.whole.iter().filter(|_| whole)) {
                let Link::Import(at) = importer.link else {
                    continue;
                };
                let import = importer.module.imports.get(at)?;
                if !importer.module.computed.contains(&import.local) {
                    continue;
                }
                let Some(test_file) = self.naming_test(importer, key, place, seen) else {
                    continue;
                };
                return Some(CallerReach {
                    caller: format!("{}[\"{key}\"]", import.local),
                    test_file,
                    setup: false,
                });
            }
        }
        None
    }

    fn is_commonjs(&self, place: &Place) -> bool {
        let file = self.graph.files.get(&place.module);
        file.and_then(|file| self.names_of(file))
            .is_some_and(|module| module.commonjs)
    }

    /// The test file that has `key` as a text: the one that takes the computed
    /// member, or one that imports it. One named after `key` says the most.
    fn naming_test(
        &self,
        importer: &Importer,
        key: &str,
        place: &Place,
        seen: &HashMap<Place, Option<Place>>,
    ) -> Option<PathBuf> {
        let helper_checks = || {
            let source = self.graph.sources.get(&normalized_path(&importer.file));
            source.is_some_and(|source| {
                let source = source.to_ascii_lowercase();
                let mut words = ASSERTS.iter().chain(&ERRORS);
                words.any(|word| source.contains(word))
            })
        };
        let texts = ['"', '\'', '`'].map(|quote| format!("{quote}{key}{quote}"));
        let names = |file: &PathBuf| {
            let path = normalized_path(file);
            is_test_file(file)
                && self.with_tests.contains_key(&path)
                && (self.asserting.contains_key(&path) || helper_checks())
                && self
                    .graph
                    .sources
                    .get(&path)
                    .is_some_and(|source| texts.iter().any(|text| source.contains(text)))
                && !self.replaces(file, place, seen)
        };
        let users = self.importers().get(&importer.path).into_iter().flatten();
        let mut found: Vec<&PathBuf> = std::iter::once(&importer.file)
            .chain(users.copied())
            .filter(|file| names(file))
            .collect();
        found.sort();
        let own = found
            .iter()
            .position(|file| super::file_stem(file).split('.').next() == Some(key));
        found.get(own.unwrap_or(0)).map(|file| (*file).clone())
    }
}
