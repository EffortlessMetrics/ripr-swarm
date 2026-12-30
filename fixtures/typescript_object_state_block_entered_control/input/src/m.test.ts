import { expect, it } from "vitest";
import { Box } from "./m";

it("empties a full box", () => {
  const box = new Box();
  box.add(1);
  box.add(2);
  box.add(3);
  box.add(4);
  box.add(5);
  expect(box.items).toEqual([]);
});
