import { describe, it, expect, vi, beforeEach } from "vitest";
import { norm } from "../src/m";

it("t", () => {
  expect(norm("abc")).toBe("abc");
});
