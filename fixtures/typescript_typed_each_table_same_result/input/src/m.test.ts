import { expect, it } from "vitest";
import { half } from "./m";

it.each([
  [0, 0],
  [1, 0],
] as const)("half of %i is %i", (n, want) => {
  expect(half(n)).toBe(want);
});
