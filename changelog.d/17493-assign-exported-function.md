<!-- section: Fixed -->
- A TypeScript function declared as `export function` and reached
  through an `Object.assign` default export (the sindresorhus/is shape,
  `const is = Object.assign(detect, { ... }); export default is`) now
  reads reached instead of `no_static_path` when a test calls the member
  on the default import; a specifier-exported assign target still withholds
  the relation (#17493).
