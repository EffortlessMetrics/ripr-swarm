<!-- section: Fixed -->
- TypeScript/JavaScript: a function that an exported function reaches through a function attached to it (`picomatch.makeRe = (input) => parse(input)`) is related to the tests of that export instead of reading `no_static_path`, and naming a property of a function (`parse.fastpaths`) no longer hides a call of it. Such reach never reads `exposed` (#20960).
