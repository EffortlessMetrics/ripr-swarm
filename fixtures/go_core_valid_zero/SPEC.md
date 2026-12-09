# Go core fixture — valid zero

Spec: RIPR-SPEC-0414

## Given

A package comment changes in a file with no behavioral expression.

## When

Run `cargo xtask fixtures go_core_valid_zero` on the retained post-image and Git patch.

## Then

The default CLI discloses the changed Go file. A zero-finding internal result requires one discovered and successfully parsed production file.

`subject.json` pins both Git trees and the patch bytes. The CLI goldens describe the dormant public router. `dispatch.json` supplies the direct-dispatch answer key for #6355. The Unix library tests run the registered adapter in diff and repository mode against the same input at two roots. The inspected files retain the syntax-only behavioral limitation. Run `cargo test -p ripr --no-default-features --features lang-rust,lang-go --lib app::check::tests::go_core` for the opt-in matrix.

## Must Not

Execute Go, download a module, or credit a missing Go run as a successful parse.
