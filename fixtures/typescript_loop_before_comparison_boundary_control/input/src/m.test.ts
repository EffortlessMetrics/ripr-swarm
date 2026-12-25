import { expect, it } from "vitest";
import { bulk } from "./m";

it("ships a full load as parcels", () => {
  expect(bulk(1000)).toBe(false);
});
