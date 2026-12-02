<!-- section: Fixed -->
- `ripr evidence-health --mutation-calibration` refuses a file that `ripr calibrate` did not write (missing or unknown `schema_version`, or no `metrics` object) and names the regenerate command, instead of reporting the calibration as loaded with zero or forged totals (#16527).
