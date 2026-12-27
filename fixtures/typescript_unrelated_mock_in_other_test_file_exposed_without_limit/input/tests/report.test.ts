import { existsSync } from "node:fs";
import { expect, test, vi } from "vitest";
import { isBulk } from "../src/gate";

vi.mock("node:fs");

test("a large order is reported as bulk", () => {
  expect(existsSync("report.txt")).toBeUndefined();
  expect(isBulk(50)).toBe(true);
});
