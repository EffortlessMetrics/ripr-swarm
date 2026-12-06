<!-- section: Fixed -->
- A changed match arm whose pattern is an enum variant (`Tier::Gold => 15`) can now start a repair when a related test's one call selects it and only weakly asserts the result, as a plain literal arm already could; the repair card's suggested assertion names the arm the drafted call must select instead of offering none (#11111).
