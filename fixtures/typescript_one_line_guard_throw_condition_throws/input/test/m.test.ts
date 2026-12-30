import { test, expect } from "vitest";
import { guard } from "../src/m";

test("t", () => {
  expect(() => guard(null, "constructor")).toThrow(TypeError);
});
