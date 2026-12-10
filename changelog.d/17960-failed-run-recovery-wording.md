<!-- section: Fixed -->
- `ripr check` no longer tells a project to "fix the failing Perl facts
  exporter" when its TypeScript or Python analysis stopped on an internal
  error. That recovery line now says it is a ripr error, to re-run, and to
  report the `ripr: internal error` text from stderr if it repeats; the Perl
  exporter advice is kept for a failed Perl run only (#17960).
