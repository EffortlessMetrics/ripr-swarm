<!-- section: Fixed -->
- MCP: `ripr_refresh` on a committed diff that only deletes files no longer suggests retrying with another base. The `empty_scope_hint` now says the diff only deleted files, names them (with `deleted_file_count`) using the same wording as the `ripr check` stderr note, and keeps only the `source` retry; before, that cause reached only the server's stderr (#16977).
