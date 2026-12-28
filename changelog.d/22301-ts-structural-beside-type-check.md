<!-- section: Fixed -->

TypeScript repair suggestions beside a type or partial check now use structural equality for multi-line returned literals, `new`/`Array.of`/`Object.assign` returns, and non-primitive returned locals, not only `return [`/`return {` (#22301).