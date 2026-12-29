import { expect, test, type Page } from "@playwright/test";

import { API, signIn } from "./support";

const REST = `${API}/rest/purchase-request`;

/** Signs `user` in and creates a personal API token from the session (scope `data:api`). */
async function dataToken(page: Page, user: string): Promise<{ token: string; scopes: string[] }> {
  await signIn(page, user);
  const cookie = (await page.context().cookies()).find((c) => c.name === "__Host-rustapex_session");
  expect(cookie).toBeDefined();
  const session = { cookie: `${cookie!.name}=${cookie!.value}` };
  const { csrf_token: csrf } = (await (await page.request.get(`${API}/auth/session`, { headers: session })).json()) as {
    csrf_token: string;
  };
  const created = await page.request.post(`${API}/auth/tokens`, {
    headers: { ...session, "x-csrf-token": csrf },
    data: { name: `e2e-${Date.now()}`, expires_in_days: 1 },
  });
  expect(created.status()).toBe(201);
  const { token, info } = (await created.json()) as { token: string; info: { scopes: string[] } };
  return { token, scopes: info.scopes };
}

test("a requester calls the REST API with a personal token (E11-001)", async ({ page, playwright }) => {
  // andi (APP_USER, department IT) creates a token from their session.
  const { token, scopes } = await dataToken(page, "andi");
  expect(scopes).toEqual(["data:api"]);
  const bearer = { authorization: `Bearer ${token}` };

  // The OpenAPI document describes the resources.
  const doc = await page.request.get(`${REST}/openapi.json`, { headers: bearer });
  expect(doc.status()).toBe(200);
  const openapi = (await doc.json()) as { openapi: string; paths: Record<string, Record<string, unknown>> };
  expect(openapi.openapi).toBe("3.1.0");
  expect(Object.keys(openapi.paths["/purchase_requests"]).sort()).toEqual(["get", "post"]);
  expect(Object.keys(openapi.paths["/purchase_requests/{key}"]).sort()).toEqual(["get", "patch"]);

  // Row policies hold: andi lists IT requests only.
  const list = await page.request.get(`${REST}/purchase_requests?total=true&page_size=100`, { headers: bearer });
  expect(list.status()).toBe(200);
  const rows = (await list.json()) as { items: { department: string }[]; total: number };
  expect(rows.total).toBeGreaterThan(0);
  expect(new Set(rows.items.map((r) => r.department))).toEqual(new Set(["IT"]));

  // Create a request; the status is the workflow's and cannot be set.
  const description = `E2E REST ${Date.now()}`;
  const made = await page.request.post(`${REST}/purchase_requests`, {
    headers: bearer,
    data: { department: "IT", description, amount: "2500000", request_date: "2026-12-01" },
  });
  expect(made.status()).toBe(201);
  const request = (await made.json()) as { id: number; status: string; request_number: string };
  expect(request.status).toBe("DRAFT");
  expect(made.headers()["location"]).toBe(`/api/v1/rest/purchase-request/purchase_requests/${request.id}`);
  const setStatus = await page.request.patch(`${REST}/purchase_requests/${request.id}`, {
    headers: bearer,
    data: { status: "APPROVED" },
  });
  expect(setStatus.status()).toBe(400);
  const otherDepartment = await page.request.post(`${REST}/purchase_requests`, {
    headers: bearer,
    data: { department: "HR", description, amount: "1" },
  });
  expect(otherDepartment.status()).toBe(403);

  // The new request shows in the report like any other.
  const found = await page.request.get(`${REST}/purchase_requests?q=${encodeURIComponent(description)}&total=true`, {
    headers: bearer,
  });
  expect(((await found.json()) as { total: number }).total).toBe(1);

  // Nobody gets in without a caller, not even to the document.
  const anonymous = await playwright.request.newContext();
  expect((await anonymous.get(`${REST}/purchase_requests`)).status()).toBe(401);
  expect((await anonymous.get(`${REST}/openapi.json`)).status()).toBe(401);
  await anonymous.dispose();
});

test("a custom endpoint returns totals within the caller's rows (E11-002)", async ({ page, playwright }) => {
  const { token } = await dataToken(page, "andi");
  const bearer = { authorization: `Bearer ${token}` };
  const totals = await page.request.get(`${REST}/v1/request_totals?total=true`, { headers: bearer });
  expect(totals.status()).toBe(200);
  const body = (await totals.json()) as { items: { department: string; status: string; requests: number }[] };
  expect(body.items.length).toBeGreaterThan(0);
  expect(new Set(body.items.map((r) => r.department))).toEqual(new Set(["IT"]));

  const drafts = await page.request.get(`${REST}/v1/request_totals?status=DRAFT`, { headers: bearer });
  expect(drafts.status()).toBe(200);
  const draftRows = (await drafts.json()) as { items: { status: string }[] };
  expect(draftRows.items.every((r) => r.status === "DRAFT")).toBe(true);

  expect((await page.request.get(`${REST}/v1/request_totals?from_date=yesterday`, { headers: bearer })).status()).toBe(400);
  expect((await page.request.get(`${REST}/v2/request_totals`, { headers: bearer })).status()).toBe(404);

  const doc = (await (await page.request.get(`${REST}/openapi.json`, { headers: bearer })).json()) as {
    paths: Record<string, { get?: { parameters?: { name: string }[] } }>;
  };
  expect(doc.paths["/v1/request_totals"].get?.parameters?.slice(0, 2).map((p) => p.name)).toEqual(["status", "from_date"]);

  const anonymous = await playwright.request.newContext();
  expect((await anonymous.get(`${REST}/v1/request_totals`)).status()).toBe(401);
  await anonymous.dispose();
});
