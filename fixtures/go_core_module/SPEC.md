# Go core fixture — module

Spec: RIPR-SPEC-0414

## Given

Two changed Go files in a module, one production file and its test.

## When

Run `cargo xtask fixtures go_core_module` on the retained post-image and Git patch.

## Then

The default CLI discloses both unsupported paths. Internal selection must parse both files. Explicit exclusion and a build without the adapter must remain distinct.

`subject.json` pins both Git trees and the patch bytes. The CLI goldens describe the dormant public router. `dispatch.json` supplies the direct-dispatch answer key for #6355. The Unix library tests run the registered adapter in diff and repository mode against the same input at two roots. The inspected files retain the syntax-only behavioral limitation. Run `cargo test -p ripr --no-default-features --features lang-rust,lang-go --lib app::check::tests::go_core` for the opt-in matrix.

The same test filter with `--features lang-rust,go-identity-preview` checks explicit exclusion and compiled unavailability. Removing the production source from the post-image while retaining its patch exercises a separate per-file read failure.

## Must Not

Execute Go, download a module, or credit a missing Go run as a successful parse.
