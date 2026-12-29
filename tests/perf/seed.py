#!/usr/bin/env python3
"""Seeds a RustAPEX server for the performance benchmark (E01-010, docs/BENCHMARKS.md).

    seed.py --url http://localhost:8080 --token rpx_… [--apps 100 --pages 100] [--sql-only]

* `--write DIR` writes the metadata documents as JSON files (for `rustapex app validate`).
* `--sql-only` prints the SQL that creates the datasets (bench_rows_100, bench_rows_10k,
  bench_rows_1m) for the application datasource; pipe it to psql. `--rows` limits the largest.
* Otherwise it creates and publishes `bench-data` (one report page per dataset) and
  `bench-001` … `bench-NNN`, each with `--pages` pages, all public (no sign-in), and is safe to
  run again: existing applications are left as they are.
Standard library only.
"""

import argparse
import json
import sys
import urllib.error
import urllib.request

DATASETS = [("100", 100), ("10k", 10_000), ("1m", 1_000_000)]
COLUMNS = ["id", "name", "category", "amount", "created_at"]


def sql(max_rows):
    out = []
    for name, rows in DATASETS:
        rows = min(rows, max_rows)
        table = f"bench_rows_{name}"
        out.append(f"""
create table if not exists {table} (
   id bigint primary key,
   name text not null,
   category text not null,
   amount numeric(12, 2) not null,
   created_at timestamptz not null
);
insert into {table} (id, name, category, amount, created_at)
select g, 'item ' || g, 'cat-' || (g % 20), (g % 1000) * 1.25,
       timestamptz '2026-01-01' + g * interval '1 minute'
  from generate_series(1, {rows}) g
on conflict (id) do nothing;
create index if not exists {table}_category on {table} (category, id);
analyze {table};""")
    return "\n".join(out) + "\n"


def data_app():
    pages = []
    for i, (name, _) in enumerate(DATASETS, start=1):
        pages.append({
            "id": f"rows_{name}",
            "page_number": i,
            "name": f"Rows {name}",
            "path": "/" if i == 1 else f"/rows-{name}",
            "type": "report",
            "regions": [{
                "id": f"report_{name}",
                "type": "report",
                "title": f"bench_rows_{name}",
                "source": {
                    "datasource": "primary",
                    "table": f"bench_rows_{name}",
                    "primary_key": "id",
                    "columns": COLUMNS,
                    "order_by": [{"column": "id", "direction": "asc"}],
                    "page_size": 25,
                },
            }],
        })
    return {
        "schema_version": "1.0",
        "application": {
            "id": "app_bench_data",
            "name": "Benchmark data",
            "slug": "bench-data",
            "version": "1.0.0",
            "home_page": "rows_100",
            "security": {"authentication": False},
        },
        "datasources": {"primary": {"type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY"}},
        "pages": pages,
    }


def catalogue_app(n, page_count):
    pages = []
    for p in range(1, page_count + 1):
        pages.append({
            "id": f"p{p}",
            "page_number": p,
            "name": f"Page {p}",
            "path": "/" if p == 1 else f"/p{p}",
            "regions": [
                {"id": f"p{p}_text", "type": "region", "title": f"Page {p} of application {n}",
                 "text": "Static content served from the published metadata."},
                {"id": f"p{p}_note", "type": "alert", "variant": "info",
                 "text": "Benchmark page (E01-010)."},
            ],
        })
    return {
        "schema_version": "1.0",
        "application": {
            "id": f"app_bench_{n:03d}",
            "name": f"Benchmark {n:03d}",
            "slug": f"bench-{n:03d}",
            "version": "1.0.0",
            "home_page": "p1",
            "security": {"authentication": False},
        },
        "pages": pages,
    }


def call(args, method, path, body=None):
    request = urllib.request.Request(
        args.url.rstrip("/") + path,
        method=method,
        data=None if body is None else json.dumps(body).encode(),
        headers={"authorization": f"Bearer {args.token}", "content-type": "application/json"},
    )
    try:
        with urllib.request.urlopen(request, timeout=60) as r:
            return r.status, r.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()


def publish(args, doc):
    slug = doc["application"]["slug"]
    status, text = call(args, "GET", f"/api/v1/applications/{slug}")
    if status == 200 and '"status":"published"' in text.replace(" ", ""):
        return "unchanged"
    if status == 404:
        status, text = call(args, "POST", "/api/v1/applications", doc)
        if status != 201:
            sys.exit(f"creating {slug} failed: {status} {text}")
    status, text = call(args, "POST", f"/api/v1/applications/{slug}/publish")
    if status != 200:
        sys.exit(f"publishing {slug} failed: {status} {text}")
    return "published"


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--url", default="http://localhost:8080")
    p.add_argument("--token")
    p.add_argument("--apps", type=int, default=100)
    p.add_argument("--pages", type=int, default=100)
    p.add_argument("--rows", type=int, default=1_000_000, help="largest dataset size")
    p.add_argument("--sql-only", action="store_true")
    p.add_argument("--write", metavar="DIR", help="write the metadata documents to DIR instead")
    args = p.parse_args()
    if args.sql_only:
        sys.stdout.write(sql(args.rows))
        return
    if args.write:
        import os
        os.makedirs(args.write, exist_ok=True)
        docs = [data_app()] + [catalogue_app(n, args.pages) for n in range(1, args.apps + 1)]
        for doc in docs:
            with open(os.path.join(args.write, doc["application"]["slug"] + ".json"), "w") as f:
                json.dump(doc, f, indent=1)
        print(f"wrote {len(docs)} documents to {args.write}")
        return
    if not args.token:
        sys.exit("--token (an API token with apps:read and apps:write) is required")
    results = {"bench-data": publish(args, data_app())}
    for n in range(1, args.apps + 1):
        doc = catalogue_app(n, args.pages)
        results[doc["application"]["slug"]] = publish(args, doc)
    counts = {}
    for r in results.values():
        counts[r] = counts.get(r, 0) + 1
    print(json.dumps({"applications": len(results), **counts}))


if __name__ == "__main__":
    main()
