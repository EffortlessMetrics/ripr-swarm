import { expect, it } from "vitest";
import { pick } from "../src/pick";

it("pick", () => {
  expect(pick(5, false)).toBe("b");
});
