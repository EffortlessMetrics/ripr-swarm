# Fixture: go_receiver_owner

Spec: RIPR-SPEC-0414

## Given

Two concrete receivers declare Score. Only the value receiver changes. Test calls it directly, Test2 calls the pointer receiver, and TestIndirect calls through an interface with the same method spelling. Redirecting either concrete call to the other receiver must invalidate its answer. The bound method value also has no admitted concrete edge. Testlower is an ordinary helper because its suffix begins with a lowercase letter. Promoting either indirect call or admitting Testlower must fail. A plain
`go test` fails vet on the name `Testlower` on both the old and new sides; with
`-vet=off` the sides behave as the answer key says.

To challenge the direct edge, redirect the call inside `Test2` to
`(Retail{}).Score()` and update its byte range and test-file digest. The
unchanged expected pointer-owner call must fail. Giving `TestIndirect` a
concrete owner must also fail.

## When

Run `cargo xtask fixtures go_receiver_owner` for the CLI and
`cargo test -p ripr --test go_owner_contract receiver_owner` for the source answer key.

## Then

The default CLI reports one unsupported changed Go file, incomplete analysis and zero findings.
The source answer key records the obligations for a future semantic producer.

## Must Not

Credit a zero-finding CLI result as a semantic match or run the Go tests.
