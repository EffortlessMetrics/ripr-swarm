import { expect, it } from "vitest";
import { surcharge } from "./surcharge";

it("adds a surcharge", () => {
  expect(surcharge(40)).toBe(5);
});
