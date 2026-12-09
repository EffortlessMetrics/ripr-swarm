import { expect, test, vi } from "vitest";
import { loadText } from "../src/load";

test("sends the json accept header", async () => {
  const fetchMock = vi.fn().mockResolvedValue(Response.json({ text: "hi" }));
  vi.stubGlobal("fetch", fetchMock);
  expect(await loadText("a")).toBe("hi");
  expect(fetchMock).toHaveBeenCalledWith("/api/a", {
    headers: { accept: "application/json" },
  });
});
