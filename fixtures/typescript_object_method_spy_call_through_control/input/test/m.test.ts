import { it, expect, vi } from "vitest";
import { api } from "../src/m";

it("t", () => {
  const spy = vi.spyOn(api, "rate");
  expect(api.rate("eu")).toBe(20);
  expect(spy).toHaveBeenCalledTimes(1);
});
