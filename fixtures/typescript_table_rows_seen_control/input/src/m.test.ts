import { expect, it } from "vitest";
import { f } from "./m";

const texts = ["a", "b--"];

for (const text of texts) {
  it(`trims ${text}`, () => {
    expect(f(text)).toBe(text[0]);
  });
}
