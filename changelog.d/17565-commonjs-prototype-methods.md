<!-- section: Fixed -->
- JavaScript preview: an edit inside a CommonJS
  `Ctor.prototype.method = function () {...}` method is now analyzed as an
  instance method of `Ctor`, so a test that calls `new Ctor(...).method()` or
  `instance.method()` relates to it, instead of reporting zero changed
  behaviors with a `member-assigned function` limitation. A method the file
  may replace or shadow (a second write of the member, `this.method = ...`,
  `Ctor.prototype = ...`, `inherits(Ctor, ...)`, a constructor that returns
  another object) keeps the limitation (#17565).
