import { it, expect } from "vitest";
import { check } from "../src/m";

it("t", async () => {
  expect(() => check(-1)).toThrow("negative value");
});
