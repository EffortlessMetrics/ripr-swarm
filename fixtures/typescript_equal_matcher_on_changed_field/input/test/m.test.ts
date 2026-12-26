import { it, expect } from "vitest";
import { build } from "../src/m";

it("t", () => {
  expect(build("bo", 40)).toEqual({ name: "bo", adult: true, level: expect.any(Number) });
});
