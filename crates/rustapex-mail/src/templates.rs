//! Message texts. Plain text built from values, never from metadata markup.

use crate::{Email, single_line};

/// What an approval request says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRequest {
    /// The recipient's address and how to greet them.
    pub to: String,
    pub greeting_name: String,
    pub application: String,
    pub workflow: String,
    pub step: String,
    /// The record's key.
    pub key: String,
    pub submitted_by: String,
    /// The due date, already formatted in the application's time zone.
    pub due: Option<String>,
    /// The inbox, when the server knows its public address.
    pub link: Option<String>,
    /// The task came to the recipient by escalation (it was overdue).
    pub escalated: bool,
    /// The recipient gets it as the delegate of this user.
    pub on_behalf_of: Option<String>,
}

/// The email asking an approver to decide a task.
#[must_use]
pub fn approval_request(r: &ApprovalRequest) -> Email {
    let v = |s: &str| single_line(s, 200);
    let mut text = format!(
        "Hello {name},\n\n{app}: request {key} is waiting for your approval.\n\n\
         Workflow:     {wf}\nStep:         {step}\nSubmitted by: {by}\n",
        name = v(&r.greeting_name),
        app = v(&r.application),
        key = v(&r.key),
        wf = v(&r.workflow),
        step = v(&r.step),
        by = v(&r.submitted_by),
    );
    if let Some(due) = &r.due {
        text.push_str(&format!("Due:          {}\n", v(due)));
    }
    if r.escalated {
        text.push_str("\nThis task was escalated to you because it was overdue.\n");
    }
    if let Some(delegator) = &r.on_behalf_of {
        text.push_str(&format!(
            "\nYou receive this as the delegate of {}.\n",
            v(delegator)
        ));
    }
    match &r.link {
        Some(link) => text.push_str(&format!(
            "\nOpen your inbox to approve, reject or return it:\n{}\n",
            single_line(link, 2_000)
        )),
        None => text.push_str("\nOpen the application's inbox to approve, reject or return it.\n"),
    }
    text.push_str("\n-- \nSent automatically by RustAPEX. Please do not reply to this message.\n");
    Email {
        to: r.to.clone(),
        subject: single_line(
            &format!(
                "[{}] {}: {} {}",
                r.application,
                if r.escalated {
                    "Overdue approval"
                } else {
                    "Approval needed"
                },
                r.workflow,
                r.key
            ),
            200,
        ),
        text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> ApprovalRequest {
        ApprovalRequest {
            to: "rina@example.com".to_owned(),
            greeting_name: "Rina".to_owned(),
            application: "Purchase Request".to_owned(),
            workflow: "Purchase Request Approval".to_owned(),
            step: "Department approval".to_owned(),
            key: "42".to_owned(),
            submitted_by: "andi".to_owned(),
            due: Some("16 Dec 2026, 10:00".to_owned()),
            link: Some("https://apps.example.com/apps/purchase-request/inbox".to_owned()),
            escalated: false,
            on_behalf_of: None,
        }
    }

    #[test]
    fn an_approval_request_names_the_request_and_links_the_inbox() {
        let e = approval_request(&request());
        assert_eq!(e.to, "rina@example.com");
        assert_eq!(
            e.subject,
            "[Purchase Request] Approval needed: Purchase Request Approval 42"
        );
        for part in [
            "Hello Rina,",
            "Purchase Request: request 42 is waiting for your approval.",
            "Step:         Department approval",
            "Submitted by: andi",
            "Due:          16 Dec 2026, 10:00",
            "https://apps.example.com/apps/purchase-request/inbox",
            "do not reply",
        ] {
            assert!(e.text.contains(part), "missing {part:?} in\n{}", e.text);
        }
        assert!(!e.text.contains("escalated"));
    }

    #[test]
    fn escalation_delegation_and_missing_link_are_said() {
        let mut r = request();
        r.escalated = true;
        r.on_behalf_of = Some("budi".to_owned());
        r.link = None;
        r.due = None;
        let e = approval_request(&r);
        assert!(
            e.subject
                .starts_with("[Purchase Request] Overdue approval:")
        );
        assert!(e.text.contains("escalated to you because it was overdue"));
        assert!(e.text.contains("as the delegate of budi"));
        assert!(e.text.contains("Open the application's inbox"));
        assert!(!e.text.contains("Due:"));
    }

    #[test]
    fn values_cannot_break_lines_or_headers() {
        let mut r = request();
        r.key = "42\nApproved: yes".to_owned();
        r.application = "App\r\nBcc: x@example.com".to_owned();
        let e = approval_request(&r);
        assert!(!e.subject.contains('\n') && !e.subject.contains('\r'));
        assert!(e.text.contains("request 42 Approved: yes is waiting"));
        assert!(!e.text.contains("\nApproved: yes"));
    }
}
