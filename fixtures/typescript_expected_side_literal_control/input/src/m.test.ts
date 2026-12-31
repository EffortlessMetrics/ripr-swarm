import { expect, it } from "vitest";
import { fee } from "./m";

it("adds the base fee", () => {
  const first = fee(1);
  const want = 4;
  expect(first).toBe(want);
});
