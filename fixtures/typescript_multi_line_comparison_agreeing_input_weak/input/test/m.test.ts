import { expect, test } from "vitest";
import { f } from "../src/m";

test("big", () => {
  expect(f(5)).toBe(true);
});
