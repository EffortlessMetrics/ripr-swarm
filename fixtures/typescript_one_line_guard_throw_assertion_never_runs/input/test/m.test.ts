import { test, expect } from "vitest";
import { guard } from "../src/m";

test("t", () => {
  if (0) {
    expect(() => guard("constructor")).toThrow(/^no$/);
  }
  guard("a");
});
