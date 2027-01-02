# Go fixture — workspace member

Spec: RIPR-SPEC-0414

## Given

The nested module has the same declared package name as its parent. Only its root workspace use entry differs between the paired snapshots.

## When

Run `cargo xtask fixtures go_workspace_member` on this repository-owned snapshot.

## Then

Known gap: RIPR-SPEC-0414 requires a changed `go.mod` or `go.work` to be reported as project-graph movement. The CLI does not do that yet and reports this manifest-only diff as complete with `no_behavioral_candidates`. The golden pins that behavior so that closing the gap (#21757) has to update it; it is not the intended answer. The JSON golden records the current CLI outcome.
`admission.json` describes the selected-root contract to replay as its producers land.

The workspace admits all three sources. `app/main.go` and `app/lib/p.go` belong to different packages of module `example.test/calc`. The nested source belongs to `example.test/nested`. Both modules declare package `calc` at their roots.

## Must Not

Use the host Go environment, a Go installation, the network or ancestor manifests to select files.
