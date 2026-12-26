import { beforeEach, expect, it, vi } from "vitest";
import { App } from "../src/m.ts";

it("at", () => {
  expect(new App().handle(10)).toBe(413);
});
it("below", () => {
  expect(new App().handle(9)).toBe(200);
});
