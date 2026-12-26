<!-- section: Fixed -->
- TypeScript/JavaScript preview: a method called on a variable built by a
  factory (`const b = box(-1); b.toJSON()`) now reaches the class method
  when the factory is an anonymous default export (`export default v => new
  Box(v)`) or a CommonJS module's whole export (`module.exports = box`,
  `export = box`), instead of reading `no_static_path`. A method called
  directly on the factory call (`box(-1).toJSON()`) is not changed by this
  entry. A test `const { box } = require(...)` over a default, aliased or
  namespace import of the same local no longer credits that import's factory,
  and a function expression named like the class it builds is no factory
  (#20493).
