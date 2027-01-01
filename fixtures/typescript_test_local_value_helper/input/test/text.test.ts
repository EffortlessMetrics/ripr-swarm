import { expect, test } from "vitest";
import { badgeText } from "../src/text";

function textFor(n: number) {
  return badgeText(n);
}

test("caps at 9+", () => {
  expect(textFor(10)).toBe("9+");
});
