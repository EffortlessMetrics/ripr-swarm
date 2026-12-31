<!-- section: Fixed -->
- TypeScript/JavaScript: a change that tests run only through another function no longer reads "no test path" because the test file registers its tests through a function of its own (`whenAccept("*", function () { it(..) })`), or because `module.exports.f = f` stands above `function f`. ripr now names the test file and says it cannot tell; negotiator had both. (#23626)
