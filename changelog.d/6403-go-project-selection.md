<!-- section: Changed -->
- A diff that changes `go.mod` or `go.work` is now reported as partial analysis with a `language_scope_unsupported` limitation, because `ripr` does not recompute the Go package scope (#6403).
