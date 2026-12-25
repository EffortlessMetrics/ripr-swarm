import { expect, it } from "vitest";
import { f } from "./m";

it("returns the expected value", () => {
  expect(f("/a?b=1?c")).toBe("/a?b=1?c");
});
