import { expect, it } from "vitest";
import { bulk } from "./m";

it("ships small orders as parcels", () => {
  expect(bulk(3)).toBe(false);
});
