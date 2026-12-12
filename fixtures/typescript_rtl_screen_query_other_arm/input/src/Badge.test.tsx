import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { Badge } from "./Badge";

test("shows a small count", () => {
  render(<Badge n={3} />);
  expect(screen.getByText("3").textContent).toBe("3");
  expect(screen.queryAllByText(/\+/).length).toBe(0);
});
