<!-- section: Fixed -->
- JavaScript preview: a CommonJS prototype method that its own source file
  replaces through an indirect prototype reach
  (`module.exports.prototype[key] = ...`, `exports.Ctor.prototype`,
  `Ctor.prototype.constructor.prototype = {...}`, `this.constructor.prototype`,
  `Object.getPrototypeOf(...)`, a `delete` of a prototype member) no longer
  reads `exposed` from a test that runs the replacement; the method keeps the
  `member-assigned function` limitation. Plain prototype reads of other
  objects (`Array.prototype.slice`) keep the method analyzed (#18227).
