import { expect, it } from "vitest";
import { ids } from "./ids";

it("lists the ids", () => {
  const rows = [{ id: 2, at: 1 }, { id: 1, at: 0 }];
  expect(ids(rows).sort()).toEqual([1, 2]);
});
