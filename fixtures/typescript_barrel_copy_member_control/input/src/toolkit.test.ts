import { expect, it } from "vitest";
import _ from "./index";

const atBound = () => _.pick(5, true);

it("is off at the bound", () => {
  expect(atBound()).toBe(false);
});
