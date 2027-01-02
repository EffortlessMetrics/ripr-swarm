<!-- section: Fixed -->
- TypeScript/JavaScript: a project folder opened through a symlink reads like the real one. A test that loads the package with `require('..')` was not found there, and every change read "no test path". (#23579)
