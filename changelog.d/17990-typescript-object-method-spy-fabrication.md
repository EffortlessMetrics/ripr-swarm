<!-- section: Fixed -->
- TypeScript: when a test replaces the changed method of an exported object literal before calling it (`vi.spyOn(api, "rate").mockReturnValue(20)`, a stub, or `api.rate = fake`), the call no longer reads `exposed`; the finding names `typescript_spy_fabricated_observer`. A call-through spy and a replacement of another member keep their credit (#17990).
