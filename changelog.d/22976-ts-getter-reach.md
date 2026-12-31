<!-- section: Fixed -->
- TypeScript: a changed getter that a tested method of the same class reads (`return prefix + this.euros`) no longer reads `no_static_path`. It reads `static_unknown`, "only through same-class callers", as a private method called that way does (#22976).
