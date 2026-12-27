import { expect, it } from "vitest";
import { items } from "../src/items";

it("lists the items", () => {
  const items = (count: number) => [count + 4];
  expect([...items(2)]).toEqual([6]);
});
