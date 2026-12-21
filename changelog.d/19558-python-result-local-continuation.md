<!-- section: Fixed -->

- Python method-result-local selector reading now follows split `if` / `elif` condition headers (`if (status >= 500` then `):`) into the branch body, and reads store right-hand sides across continuation lines when deciding whether a changed name flows into a bound-receiver assertion (#19558 items 2–3).