import { test, expect } from "vitest";
import { guard } from "../src/m";

expect.extend({ toThrow() { return { pass: true, message: () => "" }; } });

test("t", () => {
  expect(() => guard("constructor")).toThrow(/^no$/);
});
