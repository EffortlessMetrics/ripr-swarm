import { expect, test, vi } from "vitest";
import { process } from "../src/m";

test("process does not warn", () => {
  const warn = vi.spyOn(console, "warn");
  process(2);
  expect(warn.mock.calls.length).toBe(0);
});
