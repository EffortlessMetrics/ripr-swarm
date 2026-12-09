# Go fixture — redirected import

Spec: RIPR-SPEC-0414

## Given

A local package matches the import spelling, but a replace directive redirects that dependency outside the selected tree.

## When

Run `cargo xtask fixtures go_redirected_import` on this repository-owned snapshot.

## Then

The current CLI reports unsupported Go source. The import edge must remain unresolved even though a matching local name exists. The JSON golden records the current CLI outcome.
`admission.json` describes the selected-root contract to replay as its producers land.

Both sources retain their local syntax identities. No file is omitted, but the caller-to-package edge is unresolved. The local directory `lib` may not stand in for the replacement outside the root.

## Must Not

Use the host Go environment, a Go installation, the network or ancestor manifests to select files.
