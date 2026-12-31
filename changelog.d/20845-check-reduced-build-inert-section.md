<!-- section: Fixed -->
- In a binary built without `lang-python` or `lang-typescript`, the warning for a `[languages.python]`, `[languages.typescript]` or `[typescript]` section that `languages.enabled` leaves out no longer tells you to add that language, which the binary cannot analyze; it names the missing Cargo feature instead (#20845).
