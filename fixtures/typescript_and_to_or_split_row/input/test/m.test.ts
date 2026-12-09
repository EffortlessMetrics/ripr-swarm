import { describe, it, expect, vi, beforeEach } from "vitest";
import { ok } from "../src/m";

it("t", () => {
  expect(ok(true, false)).toBe(false);
});
