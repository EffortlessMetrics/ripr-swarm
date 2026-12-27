<!-- section: Fixed -->
- Rust: appending a test (or any code) after an edited function no longer reports the function's unchanged end. `check` listed the closing `}`, an unchanged `Ok(())` or the edited line's old text as changes of their own, so a finished test could not pass the agent's verify step (#21997).
