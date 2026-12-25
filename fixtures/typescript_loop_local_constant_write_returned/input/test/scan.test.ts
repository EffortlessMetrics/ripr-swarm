import { expect, test } from "vitest";
import { hasClose } from "../src/scan";

test("finds the bracket", () => {
  expect(hasClose("a,b]")).toBe(true);
});
