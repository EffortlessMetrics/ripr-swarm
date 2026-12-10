<!-- section: Fixed -->
- Perl: a fact-packet finding is now `candidate_current` only when every line the diff adds inside the change's range matches the source, not just one; the source is read once per file through the bounded reader and must still match the packet's digest (#6849).
