# Fixture: python_helper_called_through_local_alias

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`parse_str` binds `parse_escapes` to `parse_escape` or `parse_escape_multiline` depending on a flag, then calls `parse_escapes(src, 0)` (the tomli `parse_basic_str` shape). A test calls `loads("n")`, which calls `parse_str`, and asserts on the result.

## When

The `"n"` branch of `parse_escape` changes its returned position from `pos + 1` to `pos + 2`.

## Then

One `weakly_exposed` finding. The caller walk follows the call through the local alias as it follows a bare call, so `test_loads_newline` is related through `helper_owner_call` (#19035).

## Must Not

Read a silent `no_static_path` that asks for a test of `parse_escape` when `test_loads_newline` already runs it, or grade the caller-side assertion as an oracle and promote the finding to `exposed`.
