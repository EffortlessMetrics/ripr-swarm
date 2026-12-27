import { expect, it } from "vitest";
import { load } from "../src/load";

it("loads at the limit", async () => {
  expect(load(50)).toBe("ok");
});
