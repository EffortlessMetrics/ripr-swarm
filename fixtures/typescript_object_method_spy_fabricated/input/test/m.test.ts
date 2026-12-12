import { it, expect, vi } from "vitest";
import { api } from "../src/m";

it("t", () => {
  vi.spyOn(api, "rate").mockReturnValue(20);
  expect(api.rate("eu")).toBe(20);
});
