<!-- section: Fixed -->
- A new generic function's `where` clause and bound lines no longer seed `static_unknown` findings that no test could close. ripr reads the function as new when base source holds no function of that name, so once a test observes its body, `verify` can reach `complete`. Bounds added to or changed on a function that exists at base keep their findings (#17431).
