import { expect, it } from "vitest";
import { tail } from "./index";

it("drops the first", () => {
  expect(tail([1, 2])).toEqual([2]);
});
