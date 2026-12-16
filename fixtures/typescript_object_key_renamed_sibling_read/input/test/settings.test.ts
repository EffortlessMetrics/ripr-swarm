import { expect, test } from "vitest";
import { settings } from "../src/settings";

test("settings", () => {
  expect(settings(1).retries).toBe(1);
});
