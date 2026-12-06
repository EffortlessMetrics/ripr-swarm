<!-- section: Changed -->
- A bare `ripr repair` over a diff that changes Rust production lines classifies
  only the seams in the files the diff touches (plus every seam in files that
  read a changed constant). Discovery still walks the whole repository, but
  evidence and classification no longer do (measured on tokio, cold: 94-123 s
  down to 2.5-5 s). The refusal now counts other spots
  in untouched files as "not examined" instead of classifying them; the verdict
  and start for changed seams are unchanged, and `ripr repair <seam-id>` still
  searches the whole repository (#17045).
