<!-- section: Fixed -->
- `ripr evidence-health --mutation-calibration` refuses a file that is not `ripr calibrate` JSON (missing or unknown `schema_version`, or no `metrics` object) and names the regenerate command, instead of reporting the calibration as loaded with zero or invented totals. It checks format and producer schema, not who wrote an accepted file or how fresh it is (#16527).
