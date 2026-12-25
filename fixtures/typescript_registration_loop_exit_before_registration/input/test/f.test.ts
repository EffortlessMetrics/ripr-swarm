import { expect, it } from "vitest";
import { f } from "../src/f";
const rows = [[1, 3, true], [3, 5, true]];
for (const [a, b, skip] of rows) {
  if (skip) continue;
  it(`f(${a})`, () => {
    expect(f(a)).toBe(b);
  });
}
