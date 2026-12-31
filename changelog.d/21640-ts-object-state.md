<!-- section: Fixed -->
- TypeScript: a line of a method that changes its object no longer reads `exposed` when the calls the tests make never show it, as `box.add(1); expect(box.items).toEqual([1])` for a `this.flush();` added under `if (this.items.length >= this.max)`. A test that fills the box keeps its credit (#21640).
