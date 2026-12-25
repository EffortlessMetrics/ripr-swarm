import { expect, it } from "vitest";
import { joinLists } from "./m";

const sameX = (a: { x: number }, b: { x: number }) => a.x === b.x;

it("joins two lists", () => {
  expect(joinLists([{ x: 1 }], [{ x: 2 }], sameX)).toEqual([{ x: 1 }, { x: 2 }]);
});
