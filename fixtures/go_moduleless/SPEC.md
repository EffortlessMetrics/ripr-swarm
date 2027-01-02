# Go fixture — moduleless

Spec: RIPR-SPEC-0414

## Given

A GOPATH-shaped directory has no module or workspace manifest.

## When

Run `cargo xtask fixtures go_moduleless` on this repository-owned snapshot.

## Then

The changed source is unsupported at the CLI. The directory alone supplies no module identity. The JSON golden records the current CLI outcome.
`admission.json` describes the selected-root contract to replay as its producers land.

The single source has a synthetic selected-root-relative directory, `src/example.test/legacy`, and declared name `calc`. Zero sources are omitted.

## Must Not

Use the host Go environment, a Go installation, the network or ancestor manifests to select files.
