# Go core fixture — malformed mixed

Spec: RIPR-SPEC-0414

## Given

An incomplete Go expression changes beside a Rust comparison.

## When

Run `cargo xtask fixtures go_core_malformed_mixed` on the retained post-image and Git patch.

## Then

The default CLI retains the Rust findings and discloses the changed Go path. Internal Go selection must retain a parser limitation for value.go and preserve the Rust evidence.

`subject.json` pins both Git trees and the patch bytes. The CLI goldens describe the dormant public router. `dispatch.json` supplies the direct-dispatch answer key for #6355. The Unix library tests run the registered adapter in diff and repository mode against the same input at two roots. The inspected files retain the syntax-only behavioral limitation. Run `cargo test -p ripr --no-default-features --features lang-rust,lang-go --lib app::check::tests::go_core` for the opt-in matrix.

The Rust comparison and its return remain independently visible.

```expected-classes
probe:src_lib.rs:predicate:7eb2643f -> no_static_path
probe:src_lib.rs:return_value:51148f50 -> no_static_path
```

## Must Not

Execute Go, download a module, or credit a missing Go run as a successful parse.
