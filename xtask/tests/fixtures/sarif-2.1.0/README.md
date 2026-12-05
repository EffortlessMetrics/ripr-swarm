# OASIS SARIF 2.1.0 JSON schema

`sarif-schema-2.1.0.json` is the normative OASIS SARIF 2.1.0 (errata01)
JSON schema, copied byte for byte from
`https://raw.githubusercontent.com/oasis-tcs/sarif-spec/main/sarif-2.1/schema/sarif-schema-2.1.0.json`
on 2026-12-05. Its own `id` is
`https://docs.oasis-open.org/sarif/sarif/v2.1.0/errata01/os/schemas/sarif-schema-2.1.0.json`.

SHA-256: `c3b4bb2d6093897483348925aaa73af03b3e3f4bd4ca38cef26dcb4212a2682e`

It is retained test data, not a ripr output contract, so it lives outside
`schemas/`. `xtask/src/output_properties.rs` validates rendered SARIF and every
committed `fixtures/*/expected/sarif.json` golden against it with the
repository's own schema validator, alongside the GitHub code-scanning
envelope subset kept in that module.
