import Link from "next/link";
import { notFound } from "next/navigation";
import { connection } from "next/server";
import { Suspense } from "react";

import { ChangeList, CompareForm, defaultPair, YamlDiff } from "@/components/builder/version-diff";
import { ErrorPanel } from "@/components/ui/error-panel";
import { ApiError, getApplication, getDefinition, getDefinitionYaml } from "@/lib/api";
import { diffDefinitions, diffLines, hunks, summarize } from "@/lib/builder/diff";

import { signInAgainOn401 } from "../../../guard";

/**
 * What changed between two revisions (E08-013): the components added, changed and removed,
 * then the YAML text diff. Read with the user's own session (`apps:read`).
 */
export default function DiffPage({ params, searchParams }: PageProps<"/builder/apps/[slug]/diff">) {
  return (
    <Suspense fallback={<p className="text-sm text-slate-500">Loading…</p>}>
      <Diff params={params} searchParams={searchParams} />
    </Suspense>
  );
}

function revisionParam(value: string | string[] | undefined): number | null {
  if (typeof value !== "string" || !/^[1-9][0-9]{0,8}$/.test(value)) return null;
  return Number(value);
}

async function Diff({
  params,
  searchParams,
}: {
  params: Promise<{ slug: string }>;
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}) {
  await connection();
  const { slug } = await params;
  const query = await searchParams;
  const here = `/builder/apps/${encodeURIComponent(slug)}`;

  let versions;
  try {
    ({ versions } = await getApplication(slug));
  } catch (error) {
    if (error instanceof ApiError && error.status === 404) notFound();
    signInAgainOn401(error, `${here}/diff`);
    return <ErrorPanel error={error} />;
  }
  const pair = defaultPair(versions);
  const known = new Set(versions.map((v) => v.revision));
  const from = revisionParam(query.from) ?? pair?.from ?? null;
  const to = revisionParam(query.to) ?? pair?.to ?? null;

  const back = (
    <nav aria-label="Breadcrumb" className="text-sm text-slate-600">
      <Link href={`${here}?tab=history`} className="hover:underline">
        ← Versions
      </Link>
    </nav>
  );
  if (from === null || to === null) {
    return (
      <div className="flex flex-col gap-4">
        {back}
        <h1 className="text-2xl font-semibold tracking-tight">Compare revisions</h1>
        <p className="text-sm text-slate-600">This application has one revision, so there is nothing to compare yet.</p>
      </div>
    );
  }
  const unknown = [from, to].filter((r) => !known.has(r));

  let body: React.ReactNode;
  if (unknown.length > 0) {
    body = (
      <p role="alert" className="rounded-md bg-rose-50 px-3 py-2 text-sm text-rose-900">
        {unknown.map((r) => `r${r}`).join(" and ")} {unknown.length === 1 ? "does" : "do"} not exist. Pick two revisions
        from the list.
      </p>
    );
  } else {
    // Fetch first, render after: JSX is not built inside try (an error boundary's job).
    let loaded;
    try {
      const [a, b, yamlA, yamlB] = await Promise.all([
        getDefinition(slug, from),
        getDefinition(slug, to),
        getDefinitionYaml(slug, from),
        getDefinitionYaml(slug, to),
      ]);
      loaded = { changes: diffDefinitions(a.definition, b.definition), yaml: hunks(diffLines(yamlA, yamlB)) };
    } catch (error) {
      signInAgainOn401(error, `${here}/diff`);
      loaded = { error };
    }
    if ("error" in loaded) {
      body = <ErrorPanel error={loaded.error} />;
    } else {
      const { changes, yaml } = loaded;
      const counts = summarize(changes);
      body = (
        <>
          <p role="status" className="text-sm text-slate-700">
            {from === to
              ? `r${from} compared with itself: no changes.`
              : changes.length === 0
                ? `No changes from r${from} to r${to}.`
                : `${counts.added} added, ${counts.changed} changed, ${counts.removed} removed from r${from} to r${to}.`}
          </p>
          <section aria-labelledby="changes-title" className="flex flex-col gap-2">
            <h2 id="changes-title" className="text-lg font-semibold">
              Components
            </h2>
            <ChangeList changes={changes} />
          </section>
          <section aria-labelledby="yaml-title" className="flex flex-col gap-2">
            <h2 id="yaml-title" className="text-lg font-semibold">
              YAML
            </h2>
            <YamlDiff hunks={yaml} from={from} to={to} />
          </section>
        </>
      );
    }
  }

  return (
    <div className="flex flex-col gap-5">
      {back}
      <h1 className="text-2xl font-semibold tracking-tight">
        Changes from r{from} to r{to}
      </h1>
      <CompareForm slug={slug} versions={versions} from={from} to={to} />
      {body}
    </div>
  );
}
