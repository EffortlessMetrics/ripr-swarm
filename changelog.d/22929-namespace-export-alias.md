<!-- section: Fixed -->
- TypeScript: a function or component exported under another name is found when a test uses it through a namespace import, as in Radix UI's `<Menubar.Trigger />` for `export { MenubarTrigger as Trigger }`. A component built with `memo` or `forwardRef` is found by its exported name or as the default export too. (#22929)
