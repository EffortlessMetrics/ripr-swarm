import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { Badge } from "./Badge";

test("caps at 9+", () => {
  render(<Badge n={10} />);
  expect(screen.getByText("9+")).toBeInTheDocument();
});
