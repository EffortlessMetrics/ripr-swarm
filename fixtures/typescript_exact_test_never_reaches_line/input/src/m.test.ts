import { expect, it } from "vitest";
import { Menu, find } from "./m";

it("finds nothing in a closed menu", () => {
  const menu = new Menu();
  menu.add(false);
  const found = find(menu, "help");
  expect(found).toBe(null);
});
