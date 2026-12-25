<!-- section: Fixed -->
- TypeScript: overload signatures, abstract members and `declare` fields are no longer reported as changes that need a test. The wrapped header of a new function stays quiet when it holds a comment with an `@`, and with a default value only the line of that default is reported (#21212).
