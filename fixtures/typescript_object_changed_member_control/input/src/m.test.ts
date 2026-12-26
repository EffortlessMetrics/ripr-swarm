import { expect, it } from "vitest";
import { api } from "./m";

it("calculates", () => {
  expect(api.add(1, 2)).toBe(3);
});
