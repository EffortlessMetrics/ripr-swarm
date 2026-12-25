import { expect, it } from "vitest";
import { validate } from "../src/validate.ts";

it("validates", () => {
  expect(validate("abcd")).toBe(true);
  expect(validate("zzzz")).toBe(false);
  expect(validate(123)).toBe(false);
  expect(validate(null)).toBe(false);
});
