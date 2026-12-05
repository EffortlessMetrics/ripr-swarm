<!-- section: Changed -->
- A bare `ripr repair` over a diff that changes Rust production lines classifies
  only the seams in the files the diff touches (plus seams reading a changed
  constant), so a cold start on a large repository costs seconds instead of
  minutes (tokio: 94-123 s down to 2.5-5 s). The refusal now counts other spots
  in untouched files as "not examined" instead of classifying them; the verdict
  and start for changed seams are unchanged, and `ripr repair <seam-id>` still
  searches the whole repository (#17045).
