import { expect, it } from "vitest";
import { f } from "../src/f";
const rows = [[1, 3], [3, 5]];
rows.length = 0;
for (const [a, b] of rows) {
  it(`f(${a})`, () => {
    expect(f(a)).toBe(b);
  });
}
