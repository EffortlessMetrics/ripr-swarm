import { expect, it } from "vitest";
import { Url } from "../src/url";

it("reports the URL origin", () => {
  const url = new Url("host");
  expect(url).toMatchObject({ origin: "https://host" });
});
