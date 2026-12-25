import { expect, test } from "vitest";
import { greet } from "../src/greet";

test("greets a returning visitor", () => {
  greet("ann");
  expect(greet("ann")).toBe("ann: welcome back");
});
