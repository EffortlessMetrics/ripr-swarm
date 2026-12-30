import { expect, it } from "vitest";
import { Box } from "./m";

it("keeps an item", () => {
  const box = new Box();
  box.add(1);
  expect(box.items).toEqual([1]);
});
