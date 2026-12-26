import { describe, it, expect, vi, beforeEach } from "vitest";
import { ok } from "../src/m";

it("t", () => {
  expect(ok(true, true)).toBe(true);
  expect(ok(false, false)).toBe(false);
});
