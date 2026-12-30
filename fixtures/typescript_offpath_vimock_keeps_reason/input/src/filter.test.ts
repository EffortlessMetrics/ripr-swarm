import { expect, test } from "vitest";
import { filterRemote } from "./filter";

test("keeps only remote kinds", () => {
  expect(filterRemote(["remote", "onsite"])).toEqual(["remote"]);
});
