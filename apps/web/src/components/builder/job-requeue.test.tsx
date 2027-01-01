import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const { requeueJobAction } = vi.hoisted(() => ({
  requeueJobAction: vi.fn(async (_prev: unknown, form: FormData) => {
    void _prev;
    return form.get("max_attempts") === "7"
      ? { status: "error" as const, message: "Queueing a job again needs the jobs:manage permission (ADMIN).", issues: [] }
      : { status: "ok" as const, message: "The job is queued again with 3 attempts.", issues: [] };
  }),
}));
vi.mock("@/app/builder/actions", () => ({ requeueJobAction }));

import { JobRequeue } from "./job-requeue";

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const ID = "0194a0a0-0000-7000-8000-000000000001";

describe("JobRequeue", () => {
  it("asks before it queues a dead job again", async () => {
    render(<JobRequeue id={ID} maxAttempts={3} dead />);
    expect(screen.queryByRole("form", { name: "Queue the job again" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Queue again…" }));
    const attempts = screen.getByLabelText("Attempts") as HTMLInputElement;
    expect(attempts.value).toBe("3");
    fireEvent.click(screen.getByRole("button", { name: "Confirm" }));
    await waitFor(() => expect(screen.getByRole("status").textContent).toContain("queued again with 3 attempts"));
    const form = requeueJobAction.mock.calls[0][1] as FormData;
    expect(form.get("id")).toBe(ID);
    expect(screen.queryByRole("button", { name: "Queue again…" })).toBeNull();
  });

  it("offers nothing for a job that is not dead, and keeps the outcome when the job moves on", async () => {
    const { rerender } = render(<JobRequeue id={ID} maxAttempts={3} dead={false} />);
    expect(screen.queryByRole("button", { name: "Queue again…" })).toBeNull();
    rerender(<JobRequeue id={ID} maxAttempts={3} dead />);
    fireEvent.click(screen.getByRole("button", { name: "Queue again…" }));
    fireEvent.click(screen.getByRole("button", { name: "Confirm" }));
    await waitFor(() => expect(screen.getByRole("status").textContent).toContain("queued again"));
    // The page refreshes with the job queued: the confirmation stays.
    rerender(<JobRequeue id={ID} maxAttempts={3} dead={false} />);
    expect(screen.getByRole("status").textContent).toContain("queued again");
  });

  it("shows the server's refusal and lets the user cancel", async () => {
    render(<JobRequeue id={ID} maxAttempts={1} dead />);
    fireEvent.click(screen.getByRole("button", { name: "Queue again…" }));
    fireEvent.change(screen.getByLabelText("Attempts"), { target: { value: "7" } });
    fireEvent.click(screen.getByRole("button", { name: "Confirm" }));
    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("jobs:manage"));
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("button", { name: "Queue again…" })).toBeTruthy();
  });
});
