# Go fixture — build context

Spec: RIPR-SPEC-0414

## Given

Filename suffixes combine with matching modern and legacy directives. An import-C file and an assembly-backed declaration retain separate limits.

## When

Run `cargo xtask fixtures go_build_context` on this repository-owned snapshot.

## Then

With no context the constrained files are separate unresolved alternatives. The CLI currently reports the changed Go source as unsupported. The JSON golden records the current CLI outcome.
`admission.json` describes the selected-root contract to replay as its producers land.

The answer key names all 13 Go sources. With no context, five are unconstrained and eight are individually unresolved. The Linux/amd64 `fast` context selects 10 and omits three. Adding `cgo` selects 11 and omits two. Windows/arm64 without tags selects seven and omits six. The standalone modern and legacy directives must agree. The bare `linux.go`, tag-only `d_unix.go`, and directive after the package clause carry no build restriction. `native_amd64.s` supplies the assembly implementation and is outside the Go source count.

The CLI accepts all three valid context declarations and reports the changed Go file as unsupported. A non-string architecture, an unsupported target pair, and a duplicate tag each produce a configuration error before analysis.

## Must Not

Use the host Go environment, a Go installation, the network or ancestor manifests to select files.
