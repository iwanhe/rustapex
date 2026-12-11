import { ApiError } from "@/lib/api";

const hints: Record<string, string> = {
  server_unreachable: "Start the server with `rustapex server --migrate` or `docker compose up`.",
  forbidden:
    "Your account has no role that allows this. Ask an administrator: the Builder needs a platform role (ADMIN, DEVELOPER or AUDITOR), an application page needs one of its roles.",
  unauthorized: "Your session has ended. Sign in again.",
};

/** An API failure, with a hint where one helps and the request id for support (E04-009). */
export function ErrorPanel({ error, requestId }: { error: unknown; requestId?: string | null }) {
  const apiError = error instanceof ApiError ? error : null;
  const reference = apiError?.requestId ?? requestId ?? null;
  return (
    <div role="alert" className="rounded-lg border border-rose-200 bg-rose-50 p-4 text-sm text-rose-900">
      <p className="font-semibold">{apiError ? apiError.message : "Unexpected error"}</p>
      {apiError && hints[apiError.code] && <p className="mt-1 text-rose-800">{hints[apiError.code]}</p>}
      {reference && (
        <p className="mt-2 text-xs text-rose-700">
          Request ID: <code data-request-id>{reference}</code>
        </p>
      )}
    </div>
  );
}
