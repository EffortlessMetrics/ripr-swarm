import { expect, it } from "vitest";
import { colord } from "../src/colord";

it("tells big from small", () => {
  const big = colord(11);
  const small = colord(10);
  expect(big.isBig()).toBe(true);
  expect(small.isBig()).toBe(false);
});
