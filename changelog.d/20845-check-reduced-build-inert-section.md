<!-- section: Fixed -->
- In a binary built without a language's Cargo feature, the warning for a section that `languages.enabled` leaves out (`[languages.python]`, `[languages.typescript]`, `[typescript]`, and `[perl] producer` in the default build) no longer tells you to add that language, which the binary cannot analyze; it names the missing Cargo feature instead (#20845).
