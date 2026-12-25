import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { Code, Early, Hidden, Join, Named, Undef } from "./Badges";

afterEach(cleanup);

test("undef caps", () => {
  render(<Undef n={10} />);
  expect(screen.getByText("9+")).toBeInTheDocument();
});

test("early caps", () => {
  render(<Early n={10} />);
  expect(screen.getByText("9+")).toBeInTheDocument();
});

test("code caps", () => {
  render(<Code n="&#49;0" />);
  expect(screen.getByText("9+")).toBeInTheDocument();
});

test("join caps", () => {
  render(<Join n={10} />);
  expect(screen.getByText("9+")).toBeInTheDocument();
});

test("named button", () => {
  render(<Named n={10} />);
  expect(screen.getByRole("button", { name: "Save now" })).toBeInTheDocument();
});

test("hidden button", () => {
  render(<Hidden n={10} />);
  expect(screen.getByRole("button", { name: "Save now" })).toBeInTheDocument();
});
