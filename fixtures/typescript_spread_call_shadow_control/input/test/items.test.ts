import { expect, it } from "vitest";
import { items } from "../src/items";

it("lists the items", () => {
  expect([...items(2)]).toEqual([6]);
});
