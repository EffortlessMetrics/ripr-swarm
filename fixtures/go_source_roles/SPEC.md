# Go fixture — source roles

Spec: RIPR-SPEC-0414

## Given

A renamed module contains a lexical shadow, two test package roles, generated source, and repository, output and cache decoys.

## When

Run `cargo xtask fixtures go_source_roles` on this repository-owned snapshot.

## Then

Known gap: RIPR-SPEC-0414 requires a changed `go.mod` or `go.work` to be reported as project-graph movement. The CLI does not do that yet and reports this module-only diff as complete with `no_behavioral_candidates`. The golden pins that behavior so that closing the gap (#21757) has to update it; it is not the intended answer. The JSON golden records the current CLI outcome.
`admission.json` describes the selected-root contract to replay as its producers land.

The scope rows use half-open UTF-8 byte ranges. The use inside the nested block resolves to its short declaration. The return after the block resolves to the original parameter.

The answer key admits three sources in `example.test/calc/pkg` and excludes or skips seven. The production and internal-test files declare `calc`. The external test declares `calc_test`. The generated file retains its role and contributes zero ordinary production files.

## Must Not

Use the host Go environment, a Go installation, the network or ancestor manifests to select files.
