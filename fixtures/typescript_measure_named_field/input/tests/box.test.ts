import { expect, it } from "vitest";
import { Box } from "../src/box";

it("adds", () => {
  const box = new Box();
  box.add(1);
  expect(box.size).toBe(1);
});
