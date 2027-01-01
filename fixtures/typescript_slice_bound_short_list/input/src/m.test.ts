import { expect, it } from "vitest";
import { f } from "./m";

it("returns the expected value", () => {
  expect(f([1])).toEqual([1]);
});
