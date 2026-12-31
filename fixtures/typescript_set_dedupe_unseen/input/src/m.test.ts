import { expect, it } from "vitest";
import { f } from "./m";

it("keeps the order", () => {
  expect(f([2, 1])).toEqual([2, 1]);
});
