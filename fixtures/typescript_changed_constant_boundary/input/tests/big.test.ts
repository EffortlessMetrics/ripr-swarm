import { expect, it } from "vitest";
import { big } from "../src/big";

it("big", () => {
    expect(big(4)).toBe(false);
    expect(big(9)).toBe(true);
});
