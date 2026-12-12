import { expect, it } from "vitest";
import { role } from "../src/m";

it("names the role", () => {
  expect(role("bo").length).toBe(4);
});
