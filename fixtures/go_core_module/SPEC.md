# Go core fixture — module

Spec: RIPR-SPEC-0414

## Given

Two changed Go files in a module, one production file and its test.

## When

Run `cargo xtask fixtures go_core_module` on the retained post-image and Git patch.

## Then

The default CLI discloses both unsupported paths. Internal selection must parse both files. Explicit exclusion and a build without the adapter must remain distinct.

`subject.json` pins both Git trees and the patch bytes. The CLI goldens describe the dormant public router. `dispatch.json` supplies the direct-dispatch answer key for #6355. Its counts describe the expected Go run; the public CLI golden cannot attest to those counts.

## Must Not

Execute Go, download a module, or credit a missing Go run as a successful parse.
