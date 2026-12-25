import { expect, test } from "vitest";
import { overLimit } from "../src/quota";

test("allows exactly the limit", () => {
  expect(overLimit(101)).toBe(false);
});
