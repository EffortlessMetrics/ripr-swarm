<!-- section: Fixed -->
- TypeScript: a changed call that gains a literal default (`devtools.setPosition(position || 'bottom')`) now counts as tested when a mock of that method records the literal (`expect(setPositionMock).toHaveBeenCalledWith('bottom')`) and nothing else in the test or the function names it. The mock may replace the class or spy on its prototype (#21212).
