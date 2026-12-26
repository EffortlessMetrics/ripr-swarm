import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { Badge } from "./Badge";

test("caps the badge", () => {
  render(<Badge n={18} />);
  expect(screen.getByText("9+")).toBeInTheDocument();
});
