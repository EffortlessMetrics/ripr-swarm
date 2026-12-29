<!-- section: Fixed -->

- Tighten Python module-level route-client import reach: follow aliased `import_module` / `__import__` callers, literal `resolve_name`, `importorskip`, `exec`, `sys.modules`, and `mock.patch` targets, expand package `__all__` star imports, and stop global withholding from unrelated dynamic imports or coincident file stems (#21644).