<!-- section: Fixed -->
- TypeScript preview: a boundary change whose test keeps the result in a local
  (`const r = area(2, 3); expect(r).toBe(1);`) got a complete repair packet that
  repeated the test's own assertion. Where that call misses the boundary, the
  packet now asks for the boundary call, `expect(area(10, 3))`, or stays open; it also stays open where ripr cannot tell what the call's input
  does at the boundary.
  Except for a changed `throw`, it also stays open when the related assertion is
  returned or the test states how many assertions it makes (#22152, #22166).
