import { expect, it } from "vitest";
import { joinLists } from "./m";

const sameX = (a: { x: number }, b: { x: number }) => a.x === b.x;

it("keeps one of two equal items", () => {
  expect(joinLists([{ x: 1 }], [{ x: 1 }, { x: 2 }], sameX)).toEqual([{ x: 1 }, { x: 2 }]);
});
