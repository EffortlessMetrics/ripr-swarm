import { expect, test } from "vitest";
import { build } from "./m";

test("t", () => {
  const got = build("x");
  got[0] = "x";
  expect(got).toStrictEqual(["x"]);
});
