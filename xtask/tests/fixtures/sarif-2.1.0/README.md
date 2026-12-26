# OASIS SARIF 2.1.0 JSON schema

`sarif-schema-2.1.0.json` is the normative OASIS SARIF 2.1.0 (errata01)
JSON schema from
`https://raw.githubusercontent.com/oasis-tcs/sarif-spec/main/sarif-2.1/schema/sarif-schema-2.1.0.json`,
fetched on 2026-12-05. Its own `id` is
`https://docs.oasis-open.org/sarif/sarif/v2.1.0/errata01/os/schemas/sarif-schema-2.1.0.json`.

- Upstream bytes SHA-256: `c3b4bb2d6093897483348925aaa73af03b3e3f4bd4ca38cef26dcb4212a2682e`
- Retained file SHA-256: `d197211aa9e1e7e63503047729e2b53568f6e6f2d23bbc2d0426805e3ddad90c`

The retained file is the upstream document re-serialized on one line, with key
order and values unchanged, so it stays within the PR admission line limit:
`json.dumps(json.load(upstream), separators=(",", ":"), ensure_ascii=False) + "\n"`.
To check it, parse both files and compare the values; they must be equal.

It is retained test data, not a ripr output contract, so it lives outside
`schemas/`. `xtask/src/output_properties.rs` validates rendered SARIF and every
committed `fixtures/*/expected/sarif.json` golden against it with the
repository's own schema validator, alongside the GitHub code-scanning
envelope subset kept in that module.
