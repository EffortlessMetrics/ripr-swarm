<!-- section: Fixed -->
- TypeScript and JavaScript preview now reads an edit to the error thrown by a one-line guard such as `if (id === "x") throw new Error("no");` as it reads the braced spelling, so a test that pins the error gets the same verdict either way, and a test whose call never enters the guard is reported as such (#20478).
- A comment that names a TypeScript or JavaScript function no longer stops the preview from reporting that no related test call enters the guard around a change (#20478).
