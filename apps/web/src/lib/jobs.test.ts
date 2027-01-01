import { describe, expect, it } from "vitest";

import { applicationJob, isJobId, jobFilters, jobsPageQuery, jobsQuery, payloadText, runsAs, type Job } from "./jobs";

const job: Job = {
  id: "0194a0a0-0000-7000-8000-000000000001",
  kind: "app.job",
  payload: { application_id: "0194a0a0-0000-7000-8000-000000000002", job: "close_request", parameters: { id: 7 }, run_as: { user_id: "x", username: "andi" } },
  status: "dead",
  attempts: 1,
  max_attempts: 1,
  run_at: "2027-01-01T02:00:00Z",
  dedupe_key: null,
  locked_by: null,
  locked_until: null,
  last_error: "record not found",
  created_at: "2027-01-01T02:00:00Z",
  started_at: "2027-01-01T02:00:01Z",
  finished_at: "2027-01-01T02:00:02Z",
  application_id: "0194a0a0-0000-7000-8000-000000000002",
};

describe("job filters", () => {
  it("shows dead jobs unless another status is asked for", () => {
    expect(jobFilters({})).toEqual({ status: "dead" });
    expect(jobFilters({ status: "" })).toEqual({ status: "dead" });
    expect(jobFilters({ status: "all" })).toEqual({});
    expect(jobFilters({ status: "queued" })).toEqual({ status: "queued" });
  });

  it("drops values the server would refuse", () => {
    expect(jobFilters({ status: "nope", kind: "App Job", application: "Bad Slug" })).toEqual({});
    expect(jobFilters({ status: ["dead", "queued"], kind: "app.job", application: "purchase-request" })).toEqual({
      status: "dead",
      kind: "app.job",
      application: "purchase-request",
    });
  });

  it("builds the API and page queries", () => {
    expect(jobsQuery({ status: "dead", application: "purchase-request" })).toBe(
      "status=dead&application=purchase-request&limit=100",
    );
    expect(jobsQuery({}, 20)).toBe("limit=20");
    expect(jobsPageQuery({})).toBe("status=all");
    expect(jobsPageQuery({ status: "dead", kind: "app.job" })).toBe("status=dead&kind=app.job");
  });
});

describe("job summaries", () => {
  it("names the application job and who runs it", () => {
    expect(applicationJob(job)).toBe("close_request");
    expect(runsAs(job)).toBe("andi");
    const scheduled = { ...job, payload: { job: "nightly", parameters: {} } };
    expect(runsAs(scheduled)).toBe("job:nightly");
    const platform = { ...job, kind: "jobs.prune", payload: {} };
    expect(applicationJob(platform)).toBeNull();
    expect(runsAs(platform)).toBeNull();
  });

  it("checks ids and shows payloads as text", () => {
    expect(isJobId(job.id)).toBe(true);
    expect(isJobId("../etc")).toBe(false);
    expect(payloadText({ a: 1 })).toBe('{\n  "a": 1\n}');
  });
});
