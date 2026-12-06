//! Provider-bound Bolero runner-to-property receipts (#10758).

use super::{RustIndex, TestFact};
use crate::analysis::syntax::bolero_profiles;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BoleroReceipt {
    pub(super) test: TestFact,
    pub(super) input_type: String,
    pub(super) complete: bool,
}

pub(super) fn register_bolero_tests(
    index: &mut RustIndex,
    providers: &crate::analysis::workspace::ProviderPass,
) -> Result<(), String> {
    let root = providers.root();
    index.bolero_receipts.clear();
    let Some(identity) = providers.bolero().result().ok().flatten() else {
        return Ok(());
    };
    let files = index
        .files()
        .iter()
        .filter(|(_, file)| !file.used_lexical_fallback && file.source.contains("bolero"))
        .map(|(path, file)| {
            let mut profiles = bolero_profiles(&file.source);
            // Test normalization can collapse declarations with the same line
            // and name. Check the file's declarations before using that key.
            profiles.retain(|profile| {
                file.functions
                    .iter()
                    .filter(|function| {
                        function.start_line == profile.function_line
                            && function.name == profile.function_name
                    })
                    .take(2)
                    .count()
                    == 1
            });
            (path.clone(), profiles)
        })
        .filter(|(_, profiles)| !profiles.is_empty())
        .collect::<Vec<_>>();
    for (path, profiles) in files {
        crate::analysis::cancellation::checkpoint()?;
        if !identity.admits_bolero_target(root, &path) {
            continue;
        }
        for profile in profiles {
            if !profile.complete {
                continue;
            }
            let mut matches = index.tests().iter().filter(|test| {
                test.file == path
                    && test.start_line == profile.function_line
                    && test.name == profile.function_name
            });
            let (Some(test), None) = (matches.next(), matches.next()) else {
                continue;
            };
            index.bolero_receipts.insert(
                (path.clone(), test.start_line, test.name.clone()),
                BoleroReceipt {
                    test: test.clone(),
                    input_type: profile.input_type,
                    complete: profile.complete,
                },
            );
        }
    }
    Ok(())
}
