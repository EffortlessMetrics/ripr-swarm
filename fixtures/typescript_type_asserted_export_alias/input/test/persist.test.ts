import { expect, test } from "vitest";
import { persist } from "../src/middleware";

test("an older version is migrated", () => {
  expect(persist(0).migrated).toBe(true);
});
