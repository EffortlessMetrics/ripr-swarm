import { expect, test } from "vitest";
import { layout } from "../src/layout";

test("lays out a narrow page", () => {
  expect(layout(10, [])).toEqual({ size: 11, wide: false });
});
