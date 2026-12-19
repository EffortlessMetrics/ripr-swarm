<!-- section: Changed -->
- A cold repo-scoped run (`ripr check --format repo-exposure-json` and the
  formats that share its classified walk) no longer computes and writes the
  compact classified cache entry. No format has read that entry since the
  summary moved to the full classified cache, and deriving it re-walked the
  evidence for every seam: 143 s of a 381 s cold run on a 912 file
  workspace. `RIPR_COMPACT_REPO_SEAM_CACHE_MAX_SEAMS` is now ignored
  (#19043).
