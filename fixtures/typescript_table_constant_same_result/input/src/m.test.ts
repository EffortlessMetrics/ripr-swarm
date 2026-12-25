import { expect, it } from "vitest";
import { half } from "./m";

const rows = [
  [0, 0],
  [1, 0],
];

it.each(rows)("half of %i is %i", (n, want) => {
  expect(half(n)).toBe(want);
});
