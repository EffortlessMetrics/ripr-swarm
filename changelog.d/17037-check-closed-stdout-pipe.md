<!-- section: Fixed -->
- `ripr check` (human and markdown formats) writing to a closed stdout pipe (for example `ripr check | head`) now stops quietly with exit `2` instead of printing a bare `ripr progress: failed` line with no reason (#17037).
