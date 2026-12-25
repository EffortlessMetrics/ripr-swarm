import { expect, it } from "vitest";
import { f } from "./m";

it("drops a value it has seen", () => {
  expect(f([2, 1, 2])).toEqual([2, 1]);
});
