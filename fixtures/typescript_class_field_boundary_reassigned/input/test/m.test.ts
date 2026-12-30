import { beforeEach, expect, it, vi } from "vitest";
import { App } from "../src/m.ts";

it("at", () => {
  const app = new App();
  app.max = 9;
  expect(app.handle(10)).toBe(413);
});
