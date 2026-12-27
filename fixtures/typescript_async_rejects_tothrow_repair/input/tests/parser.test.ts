import { parseAsync, parseSync } from "../src/parser";

test("negative input rejects", async () => {
    await expect(parseAsync(-1)).rejects.toThrow();
});

test("negative input throws", () => {
    expect(() => parseSync(-1)).toThrow();
});
