import { expect, it } from "vitest";
import { api } from "./m";

it("calculates", () => {
  expect(api.sub(3, 2)).toBe(1);
});
