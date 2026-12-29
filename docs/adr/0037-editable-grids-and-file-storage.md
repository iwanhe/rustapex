# ADR-0037: Editable grids saved in one transaction, and files stored by reference with signed links

- Status: Accepted
- Date: 2026-12-29

## Context

Session 25 of Phase 4 covers E06-010 (#51: an editable grid that adds, changes and deletes rows,
saves them in one transaction and validates every row; acceptance: the Purchase Request lines are
edited inline) and E06-015 (#54: file upload with a storage trait, local and S3 backends, content
sniffing, size limits, an antivirus hook and signed download URLs; acceptance: executable and HTML
uploads are refused or served as an attachment, and the size limit holds on the server). The Phase
4 plan decided that files live in a storage backend (local, S3 or MinIO) and the database keeps
only a reference, downloaded with signed links.

Until now a page bound one record (the page submit pipeline, ADR-0013) and items held scalar
values in the application's own columns.

## Decision

### Editable grids (schema 1.5)

1. **A region type, not a page mode.** `editable_grid` regions have a table `source`, `items` that
   are the grid's columns (each needs the column it edits as `source`) and `grid` options:
   `parent_column`, `insert` / `update` / `delete` (default true) and `max_rows` (default 100,
   at most 1000). A grid takes no buttons or query source; columns cannot be file items, and their
   lists of values are static or a table without parents.
2. **Columns are not page items.** `Page::all_items()` leaves grid columns out, so page submit,
   validations, dynamic actions and the page state ignore them, and their names may repeat page
   item names. The grid has its own endpoints:
   `GET /api/v1/runtime/apps/{slug}/regions/{region}/grid` (columns, rows, versions, lists, rules)
   and `POST …/grid` (`{path, insert, update, delete}`).
3. **The master is the record the page opened.** With `parent_column`, the grid edits the rows
   whose column equals the key of the page's form record. `GET` takes `key`, or the session's page
   state; `POST` takes only the page state, so a batch cannot be aimed at another record. The
   master is read again through the form's table and the viewer's row policies (ADR-0029): a
   record the viewer cannot open has no rows to show or save. New rows get the master's key; the
   parent column is never a writable column.
4. **One batch, one transaction, all or nothing.** `FormAccess::save_grid` deletes, then updates,
   then inserts. Every row is locked (`for update`) within the master and the viewer's rows; a row
   that changed since it was read is a conflict (optimistic locking, ADR-0021: the client sends
   each row's `version`), a row of another master is not found, and a written row must stay inside
   the viewer's rows. Every change is audited before the commit (ADR-0010); the first failure
   rolls the whole batch back.
5. **Every row is validated before anything is written.** Format masks, `required` columns and
   lists of values are checked per row; `422 validation_failed` lists each error with its row
   (`{change, index}`) and column. Unknown columns (400), protected columns (403), changes the grid
   does not allow (403) and more than `max_rows` entries (400) are refused before anything is read.

### Files (schema 1.5)

6. **File items store a reference.** A `file` item belongs to a form region with a table source;
   its column holds the id of a stored file, never the content. `file.max_size_mb` and
   `file.accept` (MIME types or `type/*`) narrow what the item takes.
7. **Content decides the type.** `rustapex-storage::sniff` reads the bytes; the name and the
   browser's type are ignored. Programs (PE, ELF, Mach-O, Java, scripts with `#!`, WebAssembly),
   HTML, SVG, XML and text with markup are refused whatever the item accepts; so is anything not
   recognised. The metadata cannot accept active types either (`text/html`, `image/svg+xml`,
   `*/*`, `text/*` …). Without `accept`, an item takes PDF, PNG, JPEG, GIF, WebP, plain text, CSV
   and Office documents.
8. **Limits on the server.** `RUSTAPEX_UPLOAD_MAX_BYTES` (default 10 MiB) bounds every upload and
   the body read; `max_size_mb` can only lower it. Empty files are refused.
9. **An antivirus hook that fails closed.** With `RUSTAPEX_CLAMAV_ADDR`, every upload is scanned
   by ClamAV (`INSTREAM`) before it is stored; malware is refused and logged, and an unreachable
   scanner refuses uploads (503) rather than letting them through.
10. **Storage behind a trait.** `Storage` has two backends: a directory (`RUSTAPEX_STORAGE=local`,
    `RUSTAPEX_STORAGE_PATH`; files are written to a temporary name and renamed) and an
    S3-compatible bucket (`RUSTAPEX_STORAGE=s3`, `RUSTAPEX_S3_*`; Signature Version 4, path or
    virtual-host style, so AWS S3 and MinIO). Keys are random UUIDs that the server generates;
    nothing else is accepted as a key, so no name reaches a path or an object key. The
    `stored_files` table records the application, page, item, sanitised name, checked type,
    size, SHA-256, backend and uploader.
11. **Attach by submit, only your own upload.** `POST …/files` stores the file and answers its id.
    Saving the page with that id as the item's value attaches it; the server accepts only an id
    uploaded for this application, page and item by the same user, or the value the record
    already has (403 otherwise).
12. **Downloads through RustAPEX with signed links.** The page state gives each visible file item
    a link `…/files/{id}?expires=…&signature=…`, an HMAC-SHA256 of the id and expiry with
    `RUSTAPEX_FILE_LINK_SECRET` (the same on every replica; a random one otherwise), valid for
    `RUSTAPEX_FILE_LINK_TTL_SECONDS` (default 300). Only a viewer who may read the record and see
    the item gets a link. The download is always `Content-Disposition: attachment` with the
    checked type, `X-Content-Type-Options: nosniff`, `Content-Security-Policy: sandbox;
    default-src 'none'` and `Cache-Control: private, no-store`. The web app passes it through
    `/files/{slug}/{id}` with the same headers. S3 presigned URLs are not used: the bucket stays
    private and every download keeps these headers.

## Consequences

- The Purchase Request demo (1.10.0) edits its lines in a grid and takes a PDF or picture
  attachment; its schema adds `purchase_request_lines` and `purchase_requests.attachment_id`.
- Grids and file items need `schema_version: "1.5"`; older documents are valid unchanged.
- An upload that is never attached stays in storage until removed; a cleanup job for unattached
  files older than a day is a follow-up.
- Local storage is per pod unless the directory is shared (a volume or a ReadWriteMany claim);
  production with more than one replica should use S3.
- Large files go through memory once (the scanner and the backends take whole files); the limit
  keeps that bounded. Streaming uploads are a follow-up if larger files are needed.
- The Builder shows `grid` and `file` options read-only in the inspector until they get editors.
