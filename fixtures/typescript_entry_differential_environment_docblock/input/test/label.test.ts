/** @jest-environment ./test/env.js */
import { expect, it } from "vitest";
import { show } from "../src/label";

it("writes a large count", () => {
  expect(show(100)).toBe("1H");
});
