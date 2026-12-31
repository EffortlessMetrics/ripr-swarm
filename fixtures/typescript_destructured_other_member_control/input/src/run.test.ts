import { expect, it } from "vitest";
import * as mod from "./run";

it("runs", () => {
  const { run } = mod.api;
  expect(run(2)).toBe(4);
});
