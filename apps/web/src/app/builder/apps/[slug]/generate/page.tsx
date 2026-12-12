import Link from "next/link";
import { notFound } from "next/navigation";
import { connection } from "next/server";
import { Suspense } from "react";

import { GeneratePagesForm } from "@/components/builder/generate-pages-form";
import { ErrorPanel } from "@/components/ui/error-panel";
import { ApiError, getApplication, getDefinition, getSession, listTables, type DiscoveredTable } from "@/lib/api";
import { editableRevision } from "@/lib/builder/state";

import { signInAgainOn401 } from "../../../guard";

/**
 * CRUD page generator (E08-012): from a table of a datasource to a report page, a form page,
 * a menu entry and lists of values, saved to the draft. The server checks `apps:write`.
 */
export default function GeneratePage({ params, searchParams }: PageProps<"/builder/apps/[slug]/generate">) {
  return (
    <Suspense fallback={<p className="text-sm text-slate-500">Loading…</p>}>
      <Generate params={params} searchParams={searchParams} />
    </Suspense>
  );
}

const IDENTIFIER = /^[a-z][a-z0-9_]{0,62}$/;

async function Generate({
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

  let loaded;
  try {
    const [{ application, versions }, session] = await Promise.all([getApplication(slug), getSession()]);
    const editable = editableRevision(versions);
    const current = editable ? await getDefinition(slug, editable.revision) : null;
    loaded = { application, editable, current, session };
  } catch (error) {
    if (error instanceof ApiError && error.status === 404) notFound();
    signInAgainOn401(error, `${here}/generate`);
    loaded = { error };
  }

  const back = (
    <nav aria-label="Breadcrumb" className="text-sm text-slate-600">
      <Link href={here} className="hover:underline">
        ← Pages
      </Link>
    </nav>
  );
  if ("error" in loaded) {
    return (
      <div className="flex flex-col gap-6">
        {back}
        <ErrorPanel error={loaded.error} />
      </div>
    );
  }
  const { application, editable, current, session } = loaded;
  const canWrite = (session?.platform_roles ?? []).some((r) => r === "ADMIN" || r === "DEVELOPER");
  const datasources = Object.keys(current?.definition.datasources ?? {});
  const wanted = typeof query.datasource === "string" && IDENTIFIER.test(query.datasource) ? query.datasource : null;
  const selected = wanted && datasources.includes(wanted) ? wanted : (datasources[0] ?? null);

  // Discovery needs `apps:write` too; when it fails the table is typed and the server checks it.
  let tables: DiscoveredTable[] | null = null;
  let tablesError: string | null = null;
  if (selected && canWrite) {
    try {
      tables = await listTables(slug, selected);
    } catch (error) {
      signInAgainOn401(error, `${here}/generate`);
      tablesError =
        error instanceof ApiError
          ? `The tables of ${selected} could not be listed: ${error.message}`
          : `The tables of ${selected} could not be listed.`;
    }
  }

  return (
    <div className="flex flex-col gap-6">
      {back}
      <div>
        <h1 className="text-2xl font-semibold tracking-tight">Generate pages from a table</h1>
        <p className="mt-1 max-w-2xl text-sm text-slate-600">
          {application.name}: adds a report page that lists the rows, a form page that creates, edits and deletes one, a
          menu entry, and lists of values for the foreign keys. Everything lands in the draft, so you can change it in
          the Page Designer before you publish.
        </p>
      </div>
      {editable && current ? (
        <GeneratePagesForm
          slug={application.slug}
          base={current.checksum}
          datasources={datasources}
          selected={selected}
          tables={tables}
          tablesError={tablesError}
          canWrite={canWrite}
        />
      ) : (
        <p className="text-sm text-slate-600">This application has no version to edit.</p>
      )}
    </div>
  );
}
