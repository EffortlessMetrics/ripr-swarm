import { expect, it } from "vitest";
import { arm, show } from "../src/label";

it("arms", () => {
  expect(arm()).toBeUndefined();
});

it("writes a large count", () => {
  expect(show(100)).toBe("1H");
});
