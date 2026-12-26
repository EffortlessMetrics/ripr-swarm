<!-- section: Fixed -->
- TypeScript: tests registered through a uvu suite (`const Dates = suite("Date"); Dates("flat", () => { .. }); Dates.run();`) are read like uvu's own `test`. Before, a change they check read as if no test called the function (#11137).
