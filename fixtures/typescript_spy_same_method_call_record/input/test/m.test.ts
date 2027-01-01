import { expect, test, vi } from "vitest";
import { process } from "../src/m";

test("process logs once", () => {
  const log = vi.spyOn(console, "log");
  process(2);
  expect(log.mock.calls.length).toBe(1);
});
