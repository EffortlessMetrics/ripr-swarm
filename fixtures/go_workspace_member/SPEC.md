# Go fixture — workspace member

Spec: RIPR-SPEC-0414

## Given

The nested module has the same declared package name as its parent. Only its root workspace use entry differs between the paired snapshots.

## When

Run `cargo xtask fixtures go_workspace_member` on this repository-owned snapshot.

## Then

The manifest-only diff must disclose one incomplete Go project input. The JSON golden records the current CLI outcome.
`admission.json` describes the selected-root contract to replay as its producers land.

The workspace admits all three sources. `app/main.go` and `app/lib/p.go` belong to different packages of module `example.test/calc`. The nested source belongs to `example.test/nested`. Both modules declare package `calc` at their roots.

## Must Not

Use the host Go environment, a Go installation, the network or ancestor manifests to select files.
