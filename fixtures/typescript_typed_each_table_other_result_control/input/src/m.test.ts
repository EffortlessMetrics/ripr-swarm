import { expect, it } from "vitest";
import { half } from "./m";

it.each([
  [0, 0],
  [9, 3],
] as const)("half of %i is %i", (n, want) => {
  expect(half(n)).toBe(want);
});
