<!-- section: Fixed -->
- JavaScript/TypeScript check now discloses a function at the end of a member assignment chain (express `res.set = res.header = function header() {...}`) as an unextracted `member-assigned function`, so a change inside it reads "analysis incomplete" instead of "no changed line is behavior ripr checks (analysis complete)" (#17148).
