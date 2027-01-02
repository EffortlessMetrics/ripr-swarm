<!-- section: Fixed -->
- TypeScript/JavaScript: a test that runs the changed function through a one-line helper of its own file, such as `const setUp = (n) => renderHook(() => useCounter(n))`, is now listed as a related test. The finding still says ripr cannot tell whether the test would notice; the link gives no credit (#23750).
