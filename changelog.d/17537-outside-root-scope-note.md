<!-- section: Fixed -->
- `ripr check --root <package>` now says when changed files elsewhere in the repository were left out of a result that has findings. The human output adds a scope note after the analysis outcome, and other formats print one stderr note, each naming the files and the command that analyzes them too (#17537).
