# Go fixture — package conflict

Spec: RIPR-SPEC-0414

## Given

Two ordinary Go declarations in the same module directory disagree on the package name.

## When

Run `cargo xtask fixtures go_package_conflict` on this repository-owned snapshot.

## Then

The CLI reports unsupported Go source. Package-level authority must be withheld for both source rows. The JSON golden records the current CLI outcome.
`admission.json` describes the selected-root contract to replay as its producers land.

Both source paths remain visible. Zero have an authoritative package identity and two carry a conflicting-declarations limitation.

## Must Not

Use the host Go environment, a Go installation, the network or ancestor manifests to select files.
