import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { Badge } from "./Badge";
import { Legend } from "./Legend";

test("shows the legend", () => {
  render(
    <div>
      <Badge n={3} />
      <Legend />
    </div>,
  );
  expect(screen.getByText("9+")).toBeInTheDocument();
});
