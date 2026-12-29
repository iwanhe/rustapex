import { expect, test } from "@playwright/test";

import { createAndOpen, signIn } from "./support";

/** The stack's Mailpit API (deploy/compose: web UI and API on 127.0.0.1:8025). */
const MAILPIT = process.env.MAILPIT_URL ?? "http://127.0.0.1:8025";

interface Summary {
  ID: string;
  Subject: string;
}

test("submitting a request emails the approver a plain-text approval request (E11-005)", async ({ page, request }) => {
  const description = `E2E email ${Date.now()}`;
  await signIn(page, "andi");
  await createAndOpen(page, description, "3.000.000");
  const key = new URL(page.url()).searchParams.get("key");
  expect(key).toBeTruthy();
  await page.getByTestId("workflow-panel").getByRole("button", { name: "Submit for approval" }).click();
  await expect(page.getByTestId("workflow-status")).toContainText("In approval: Department approval");

  // The job worker sends it within a few seconds; rina (APPROVER) is rina@example.test.
  const subject = `[Purchase Request] Approval needed: Purchase Request Approval ${key}`;
  let id = "";
  await expect
    .poll(
      async () => {
        const res = await request.get(`${MAILPIT}/api/v1/search`, {
          params: { query: "to:rina@example.test", limit: "200" },
        });
        if (!res.ok()) return "";
        const body = (await res.json()) as { messages: Summary[] };
        id = body.messages.find((m) => m.Subject === subject)?.ID ?? "";
        return id;
      },
      { timeout: 30_000, message: "approval email for rina" },
    )
    .not.toBe("");

  const message = (await (await request.get(`${MAILPIT}/api/v1/message/${id}`)).json()) as {
    From: { Address: string };
    To: { Address: string }[];
    Text: string;
    HTML: string;
  };
  expect(message.To.map((t) => t.Address)).toEqual(["rina@example.test"]);
  expect(message.From.Address).toBe("no-reply@rustapex.localhost");
  // Plain text only, with the request, the step and the inbox link.
  expect(message.HTML).toBe("");
  expect(message.Text).toContain(`Purchase Request: request ${key} is waiting for your approval.`);
  expect(message.Text).toContain("Step:         Department approval");
  expect(message.Text).toContain("Submitted by: andi");
  expect(message.Text).toContain("Due:");
  expect(message.Text).toContain("http://localhost:3000/apps/purchase-request/inbox");
  // The requester is not an approver and gets nothing.
  const toAndi = await request.get(`${MAILPIT}/api/v1/search`, {
    params: { query: "to:andi@example.test", limit: "200" },
  });
  const andi = ((await toAndi.json()) as { messages: Summary[] }).messages;
  expect(andi.filter((m) => m.Subject.endsWith(` ${key}`))).toEqual([]);
});
