import { expect, test } from "vitest";
import { f } from "../src/m";

test("at one", () => {
  expect(f(1)).toBe(true);
});
