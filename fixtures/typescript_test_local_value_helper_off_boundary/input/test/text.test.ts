import { expect, test } from "vitest";
import { badgeText } from "../src/text";

function textFor(n: number) {
  return badgeText(n);
}

test("small counts stay plain", () => {
  expect(textFor(3)).toBe("3");
});
