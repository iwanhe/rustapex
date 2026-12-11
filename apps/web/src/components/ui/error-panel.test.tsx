import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("server-only", () => ({}));

import { ApiError } from "@/lib/api";

import { ErrorPanel } from "./error-panel";

afterEach(cleanup);

describe("ErrorPanel", () => {
  it("shows the server's request id for support", () => {
    render(<ErrorPanel error={new ApiError(500, "internal", "Internal error", "3f2504e0-4f89-41d3-9a0c-0305e82c3301")} />);
    expect(screen.getByRole("alert").textContent).toContain("Request ID: 3f2504e0-4f89-41d3-9a0c-0305e82c3301");
  });

  it("falls back to the page's request id and to a generic message", () => {
    render(<ErrorPanel error={new Error("boom")} requestId="abc" />);
    const alert = screen.getByRole("alert").textContent ?? "";
    expect(alert).toContain("Unexpected error");
    expect(alert).not.toContain("boom");
    expect(alert).toContain("Request ID: abc");
  });
});
