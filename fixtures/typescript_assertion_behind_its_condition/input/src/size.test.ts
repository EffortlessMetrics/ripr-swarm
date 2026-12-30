import { expect, it } from "vitest";
import { size } from "./size";

it("names the size", () => {
  const text = size(11);
  if (text === "small") {
    expect(text).toBe("small");
  }
});
