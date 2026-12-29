# ADR-0027: Email notifications as background jobs, plain text only

- Status: Accepted
- Date: 2026-12-29

## Context

E11-005 (#61) asks for workflow notifications by email: an approver learns that a request
waits for them. The platform has a job queue (ADR-0026). Messages must never render HTML from
metadata, and the first deployment sends through Google Workspace.

## Decision

1. **The engine enqueues, a job sends.** When the workflow engine creates a task, or reassigns
   it by escalation (ADR-0025), it enqueues `mail.approval_request` (`task_id`, `reason`)
   **in the same transaction**. The job exists exactly when the task does; there is no lost or
   phantom email. The dedupe key `mail.approval_request:<task>:<reason>` keeps one job per task
   and reason.
2. **Recipients are whoever may decide the task when the job runs:**
   - the task's named users;
   - the active holders of its application role;
   - their active delegates (E09-009), each told on whose behalf.

   A task that is no longer open is not announced. Users without an email address or with a
   disabled account are skipped.
3. **Each recipient once.** Every outcome goes into `notification_deliveries`: `sent`, or
   `skipped` with the reason. The table is unique per notification kind, task, reason and user,
   so a retried job (ADR-0026 backoff) mails only the people it did not reach.
4. **Plain text, values as text.**
   - Messages are `text/plain`. The template is code, not metadata, and nothing is rendered
     as HTML.
   - Values in the subject and in single-line fields (application, workflow, step, key, names)
     lose control characters, so a value cannot add headers or lines.
   - A message holds the application, workflow, step, record key, requester, due date and
     inbox link. It never holds record data.
5. **SMTP through `lettre` with rustls**, in the new crate `rustapex-mail`.
   - Configuration: `RUSTAPEX_SMTP_URL` (`smtp://host:port?tls=required` for STARTTLS,
     `smtps://host:465` for implicit TLS), `RUSTAPEX_SMTP_USERNAME` / `RUSTAPEX_SMTP_PASSWORD`,
     `RUSTAPEX_MAIL_FROM`, and `RUSTAPEX_PUBLIC_URL` for links.
   - Refused at start-up:
     - credentials over an unencrypted connection;
     - credentials inside the URL;
     - a username without a password;
     - an SMTP URL without a sender.
   - Without `RUSTAPEX_SMTP_URL`, notification jobs succeed without sending.
6. **Mailpit in Docker Compose.** The single-node stack catches all mail in Mailpit
   (`127.0.0.1:8025`) by default. The browser test reads the approval email through
   Mailpit's API.

## Consequences

- Google Workspace works over `smtp.gmail.com:587?tls=required` with an app password (or the
  Workspace SMTP relay). The sender must be the authenticated user or one of its aliases.
- Per-user notification preferences, digests, decision emails to the requester and HTML
  layouts are not part of this decision. Each would be another job kind and template.
- Email content is fixed English text for now; localisation follows the platform's i18n work.
