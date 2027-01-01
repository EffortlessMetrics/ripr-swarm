<!-- section: Fixed -->
- TypeScript preview: a changed message of your own error class is judged by what the class does with it. A check no longer counts when the class hides the change (`super("too low")`), and it now counts for `if (bad) throw new NotFoundError("..")` on one line (#23134).
