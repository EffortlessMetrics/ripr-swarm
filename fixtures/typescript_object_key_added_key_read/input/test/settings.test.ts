import { expect, test } from "vitest";
import { settings } from "../src/settings";

test("settings", () => {
  expect(settings(1).timeout).toBe(5);
});
