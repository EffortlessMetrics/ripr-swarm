import { expect, test } from "vitest";
import { f } from "./m";

test("t", () => {
  expect(f(-4)).toBe(0);
});
