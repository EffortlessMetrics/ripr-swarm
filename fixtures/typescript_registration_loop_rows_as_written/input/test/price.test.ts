import { expect, it } from "vitest";
import { price } from "../src/price";
const rows = [[10, 2]];
for (const [q, w] of rows) {
  it(`price(${q})`, () => {
    expect(price(q)).toBe(w);
  });
}
