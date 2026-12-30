import { expect, it } from "vitest";
import { Menu, find } from "./m";

it("labels an added item", () => {
  const menu = new Menu();
  const item: { group?: string } = {};
  menu.add(item);
  expect(item.group).toBe("main");
});
