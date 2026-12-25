import { expect, it } from "vitest";
import { load } from "./m";

it("rejects a negative id", async () => {
  await expect(load(-1)).rejects.toMatchObject({ message: "bad id -1" });
});
