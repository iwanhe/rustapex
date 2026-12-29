// RustAPEX performance benchmark (E01-010, NFR-001; method in docs/BENCHMARKS.md).
//
//   k6 run -e BASE_URL=http://localhost:8080 -e VUS=50 -e DURATION=60s tests/perf/bench.js
//
// Every virtual user loops over a weighted mix of runtime requests against the applications
// seed.py published (bench-001 … bench-NNN, 100 pages each; bench-data with reports over 100,
// 10k and 1M rows). Requests are tagged by kind; the NFR-001 target (p95 < 300 ms excluding
// database workload) is a threshold on the kinds whose answer comes from the published
// metadata (page, shell, access, health). Report rows are measured per dataset size and only
// guarded against regressions (ROWS_MS): they include the application database's work.
import http from 'k6/http';
import { check } from 'k6';

const BASE = (__ENV.BASE_URL || 'http://localhost:8080').replace(/\/$/, '');
const APPS = Number(__ENV.APPS || 100);
const PAGES = Number(__ENV.PAGES || 100);
const VUS = Number(__ENV.VUS || 50);
const DURATION = __ENV.DURATION || '60s';
const DATASETS = (__ENV.DATASETS || '100,10k,1m').split(',');
const LABEL = __ENV.LABEL || `${VUS} users`;
const OUT = __ENV.OUT || '';
const TARGET_MS = Number(__ENV.TARGET_MS || 300);
// Report rows include the application database's work: a regression guard, not the target.
const ROWS_MS = Number(__ENV.ROWS_MS || 2000);

const KINDS = ['page', 'shell', 'access', 'health', 'rows'];
const thresholds = {
  http_req_failed: ['rate<0.01'],
  'http_req_duration{kind:page}': [`p(95)<${TARGET_MS}`],
  'http_req_duration{kind:shell}': [`p(95)<${TARGET_MS}`],
  'http_req_duration{kind:access}': [`p(95)<${TARGET_MS}`],
  'http_req_duration{kind:health}': [`p(95)<${TARGET_MS}`],
};
// Request counts per kind and dataset (k6 keeps sub-metrics only for thresholds).
for (const k of KINDS) thresholds[`http_reqs{kind:${k}}`] = ['count>=0'];
for (const d of DATASETS) thresholds[`http_reqs{kind:rows,dataset:${d}}`] = ['count>=0'];
for (const d of DATASETS) thresholds[`http_req_duration{kind:rows,dataset:${d}}`] = [`p(95)<${ROWS_MS}`];

export const options = {
  scenarios: {
    runtime: { executor: 'constant-vus', vus: VUS, duration: DURATION },
  },
  thresholds,
  summaryTrendStats: ['avg', 'med', 'p(90)', 'p(95)', 'p(99)', 'max'],
  discardResponseBodies: true,
};

const pick = (n) => 1 + Math.floor(Math.random() * n);
const app = () => `bench-${String(pick(APPS)).padStart(3, '0')}`;
const pagePath = () => {
  const p = pick(PAGES);
  return p === 1 ? '/' : `/p${p}`;
};
const ROW_PAGES = { '100': 4, '10k': 400, '1m': 40000 };

function get(url, tags) {
  const r = http.get(url, { tags });
  check(r, { 'status is 2xx': (res) => res.status >= 200 && res.status < 300 });
}

export default function () {
  const roll = Math.random();
  if (roll < 0.45) {
    get(`${BASE}/api/v1/runtime/apps/${app()}/page?path=${encodeURIComponent(pagePath())}`, {
      kind: 'page',
      name: 'GET /api/v1/runtime/apps/{slug}/page',
    });
  } else if (roll < 0.6) {
    get(`${BASE}/api/v1/runtime/apps/${app()}`, { kind: 'shell', name: 'GET /api/v1/runtime/apps/{slug}' });
  } else if (roll < 0.7) {
    get(`${BASE}/api/v1/runtime/apps/${app()}/access?path=${encodeURIComponent(pagePath())}`, {
      kind: 'access',
      name: 'GET /api/v1/runtime/apps/{slug}/access',
    });
  } else if (roll < 0.72) {
    get(`${BASE}/health`, { kind: 'health', name: 'GET /health' });
  } else {
    const d = DATASETS[Math.floor(Math.random() * DATASETS.length)];
    const page = pick(ROW_PAGES[d]);
    get(
      `${BASE}/api/v1/runtime/apps/bench-data/regions/report_${d}/rows?page=${page}&page_size=25`,
      { kind: 'rows', dataset: d, name: `GET rows ${d}` },
    );
  }
}

function row(data, metric, title) {
  const m = data.metrics[metric];
  if (!m) return null;
  const v = m.values;
  const counted = data.metrics[metric.replace('http_req_duration', 'http_reqs')];
  v.count = counted ? counted.values.count : undefined;
  const f = (x) => (x === undefined ? '' : x.toFixed(1));
  const ok = m.thresholds ? Object.values(m.thresholds).every((t) => t.ok) : true;
  return `| ${title} | ${v.count ?? ''} | ${f(v.med)} | ${f(v['p(95)'])} | ${f(v['p(99)'])} | ${f(v.max)} | ${ok ? 'pass' : 'FAIL'} |`;
}

export function handleSummary(data) {
  // Per-kind trends exist only as threshold sub-metrics; k6 names them like the threshold.
  const lines = [
    `### ${LABEL} for ${DURATION} (${APPS} applications × ${PAGES} pages)`,
    '',
    '| Requests | Count | Median ms | p95 ms | p99 ms | Max ms | Threshold |',
    '|---|---|---|---|---|---|---|',
  ];
  const kinds = [
    ['http_req_duration{kind:page}', 'Page definition (metadata)'],
    ['http_req_duration{kind:shell}', 'Application shell (metadata)'],
    ['http_req_duration{kind:access}', 'Page access check (metadata)'],
    ['http_req_duration{kind:health}', 'Liveness'],
  ];
  for (const d of DATASETS) kinds.push([`http_req_duration{kind:rows,dataset:${d}}`, `Report rows, ${d} rows (database)`]);
  for (const [metric, title] of kinds) {
    const r = row(data, metric, title);
    if (r) lines.push(r);
  }
  const reqs = data.metrics.http_reqs ? data.metrics.http_reqs.values : {};
  const failed = data.metrics.http_req_failed ? data.metrics.http_req_failed.values.rate : 0;
  lines.push('', `Throughput ${(reqs.rate || 0).toFixed(0)} requests/s, ${(failed * 100).toFixed(2)} % failed.`, '');
  const markdown = lines.join('\n');
  const out = { stdout: `${markdown}\n` };
  if (OUT) {
    out[`${OUT}.md`] = `${markdown}\n`;
    out[`${OUT}.json`] = JSON.stringify(data, null, 2);
  }
  return out;
}
