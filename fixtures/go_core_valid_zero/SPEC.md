# Go core fixture — valid zero

Spec: RIPR-SPEC-0414

## Given

A package comment changes in a file with no behavioral expression.

## When

Run `cargo xtask fixtures go_core_valid_zero` on the retained post-image and Git patch.

## Then

The default CLI discloses the changed Go file. A zero-finding internal result requires one discovered and successfully parsed production file.

`subject.json` pins both Git trees and the patch bytes. The CLI goldens describe the dormant public router. `dispatch.json` supplies the direct-dispatch answer key for #6355. Its counts describe the expected Go run; the public CLI golden cannot attest to those counts.

## Must Not

Execute Go, download a module, or credit a missing Go run as a successful parse.
