//! RustAPEX email notifications (E11-005, ADR-0027).
//!
//! Messages are **plain text only**: nothing from metadata, records or users is ever rendered
//! as HTML, and every value is inserted as text. Single-line values (names, keys, subjects) lose
//! control characters, so they cannot add headers or lines. Sending is SMTP through `lettre`
//! over rustls; [`MemoryMailer`] records messages for tests.

mod templates;

use async_trait::async_trait;
use lettre::message::header::ContentType;
use lettre::message::{Mailbox, Message};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use std::sync::Mutex;
use std::time::Duration;

pub use templates::{ApprovalRequest, approval_request};

/// One message to one recipient.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Email {
    /// The recipient's address.
    pub to: String,
    pub subject: String,
    /// The plain-text body.
    pub text: String,
}

/// SMTP settings. The password is never printed.
#[derive(Clone)]
pub struct MailConfig {
    /// `smtp://host:port` (with `?tls=required` for STARTTLS) or `smtps://host:port`
    /// (implicit TLS). Credentials do not belong in the URL; use `username` / `password`.
    pub smtp_url: String,
    /// The sender, `Name <address>` or `address`.
    pub from: String,
    pub username: Option<String>,
    pub password: Option<String>,
}

impl std::fmt::Debug for MailConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MailConfig")
            .field("smtp_url", &self.smtp_url)
            .field("from", &self.from)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MailError {
    /// The SMTP settings cannot work (bad URL, sender, credentials without TLS).
    #[error("mail configuration: {0}")]
    Config(String),
    /// A recipient address is not an email address.
    #[error("invalid recipient address `{0}`")]
    Address(String),
    /// The server refused the message or could not be reached.
    #[error("sending failed: {0}")]
    Send(String),
}

/// Sends messages.
#[async_trait]
pub trait Mailer: Send + Sync + std::fmt::Debug {
    async fn send(&self, email: &Email) -> Result<(), MailError>;
}

/// Text for a header: no control characters, whitespace collapsed, at most `max` characters.
#[must_use]
pub fn single_line(value: &str, max: usize) -> String {
    value
        .split(|c: char| c.is_control() || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

/// SMTP through `lettre` (rustls).
pub struct SmtpMailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
    url: String,
}

impl std::fmt::Debug for SmtpMailer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmtpMailer")
            .field("url", &self.url)
            .field("from", &self.from.to_string())
            .finish_non_exhaustive()
    }
}

/// Whether `url` encrypts the connection: implicit TLS or STARTTLS required.
fn encrypted(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("smtps://") || lower.contains("tls=required")
}

impl SmtpMailer {
    /// Checks the settings and prepares the transport (it connects on the first message).
    /// Refused: an unparsable URL or sender, credentials in the URL, and a username or
    /// password over a connection that is not encrypted.
    pub fn new(config: &MailConfig) -> Result<Self, MailError> {
        let from: Mailbox = config.from.parse().map_err(|_| {
            MailError::Config(format!("sender `{}` is not an address", config.from))
        })?;
        let lower = config.smtp_url.to_ascii_lowercase();
        if !(lower.starts_with("smtp://") || lower.starts_with("smtps://")) {
            return Err(MailError::Config(
                "the SMTP URL starts with smtp:// or smtps://".to_owned(),
            ));
        }
        let authority = lower
            .split_once("://")
            .map_or("", |(_, rest)| rest.split(['/', '?']).next().unwrap_or(""));
        if authority.contains('@') {
            return Err(MailError::Config(
                "put SMTP credentials in RUSTAPEX_SMTP_USERNAME / RUSTAPEX_SMTP_PASSWORD, not in the URL"
                    .to_owned(),
            ));
        }
        let mut builder = AsyncSmtpTransport::<Tokio1Executor>::from_url(&config.smtp_url)
            .map_err(|e| MailError::Config(format!("SMTP URL: {e}")))?
            .timeout(Some(Duration::from_secs(30)));
        match (&config.username, &config.password) {
            (Some(user), Some(pass)) => {
                if !encrypted(&config.smtp_url) {
                    return Err(MailError::Config(
                        "SMTP credentials need an encrypted connection: use smtps:// or ?tls=required"
                            .to_owned(),
                    ));
                }
                builder = builder.credentials(Credentials::new(user.clone(), pass.clone()));
            }
            (None, None) => {}
            _ => {
                return Err(MailError::Config(
                    "set both the SMTP username and password, or neither".to_owned(),
                ));
            }
        }
        Ok(Self {
            transport: builder.build(),
            from,
            url: config.smtp_url.clone(),
        })
    }

    /// The message `email` becomes: plain text, from the configured sender.
    pub fn message(&self, email: &Email) -> Result<Message, MailError> {
        build(&self.from, email)
    }
}

fn build(from: &Mailbox, email: &Email) -> Result<Message, MailError> {
    let to: Mailbox = single_line(&email.to, 320)
        .parse()
        .map_err(|_| MailError::Address(single_line(&email.to, 80)))?;
    Message::builder()
        .from(from.clone())
        .to(to)
        .subject(single_line(&email.subject, 200))
        .header(ContentType::TEXT_PLAIN)
        .body(email.text.clone())
        .map_err(|e| MailError::Send(e.to_string()))
}

#[async_trait]
impl Mailer for SmtpMailer {
    async fn send(&self, email: &Email) -> Result<(), MailError> {
        let message = self.message(email)?;
        self.transport
            .send(message)
            .await
            .map(|_| ())
            .map_err(|e| MailError::Send(e.to_string()))
    }
}

/// Keeps messages instead of sending them (tests). Addresses listed in `fail_for` fail.
#[derive(Debug, Default)]
pub struct MemoryMailer {
    sent: Mutex<Vec<Email>>,
    fail_for: Mutex<Vec<String>>,
}

impl MemoryMailer {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Messages to `address` fail from now on.
    pub fn fail_for(&self, address: &str) {
        if let Ok(mut f) = self.fail_for.lock() {
            f.push(address.to_owned());
        }
    }

    /// Messages to `address` succeed again.
    pub fn heal(&self, address: &str) {
        if let Ok(mut f) = self.fail_for.lock() {
            f.retain(|a| a != address);
        }
    }

    #[must_use]
    pub fn sent(&self) -> Vec<Email> {
        self.sent.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

#[async_trait]
impl Mailer for MemoryMailer {
    async fn send(&self, email: &Email) -> Result<(), MailError> {
        // The same checks as SMTP, without a server.
        let from: Mailbox = "RustAPEX <rustapex@example.test>"
            .parse()
            .map_err(|_| MailError::Config("sender".to_owned()))?;
        build(&from, email)?;
        if self
            .fail_for
            .lock()
            .map(|f| f.contains(&email.to))
            .unwrap_or(false)
        {
            return Err(MailError::Send(format!("refused for {}", email.to)));
        }
        if let Ok(mut s) = self.sent.lock() {
            s.push(email.clone());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(url: &str, user: Option<&str>, pass: Option<&str>) -> MailConfig {
        MailConfig {
            smtp_url: url.to_owned(),
            from: "RustAPEX <iwan@example.com>".to_owned(),
            username: user.map(str::to_owned),
            password: pass.map(str::to_owned),
        }
    }

    #[test]
    fn single_line_values_cannot_add_headers() {
        assert_eq!(
            single_line("Hello\r\nBcc: evil@example.com", 200),
            "Hello Bcc: evil@example.com"
        );
        assert_eq!(single_line("  a \t b  ", 200), "a b");
        assert_eq!(single_line("abcdef", 3), "abc");
    }

    #[tokio::test]
    async fn smtp_settings_are_checked() {
        // Plain local relay (Mailpit) without credentials is fine.
        SmtpMailer::new(&config("smtp://mailpit:1025", None, None)).unwrap();
        // The compose default sender parses.
        let mut compose = config("smtp://mailpit:1025", None, None);
        compose.from = "RustAPEX <no-reply@rustapex.localhost>".to_owned();
        SmtpMailer::new(&compose).unwrap();
        // Google Workspace: STARTTLS on 587 or implicit TLS on 465, with credentials.
        SmtpMailer::new(&config(
            "smtp://smtp.gmail.com:587?tls=required",
            Some("iwan@example.com"),
            Some("app-password"),
        ))
        .unwrap();
        SmtpMailer::new(&config("smtps://smtp.gmail.com:465", Some("u"), Some("p"))).unwrap();
        let refused = |c: MailConfig| match SmtpMailer::new(&c) {
            Err(MailError::Config(m)) => m,
            other => panic!("expected a config error, got {other:?}"),
        };
        assert!(
            refused(config("smtp://smtp.gmail.com:587", Some("u"), Some("p")))
                .contains("encrypted")
        );
        assert!(
            refused(config(
                "smtp://u:p@smtp.gmail.com:587?tls=required",
                None,
                None
            ))
            .contains("not in the URL")
        );
        assert!(refused(config("smtps://smtp.gmail.com:465", Some("u"), None)).contains("both"));
        assert!(refused(config("http://mail", None, None)).contains("smtp://"));
        let mut bad_from = config("smtp://mailpit:1025", None, None);
        bad_from.from = "not an address".to_owned();
        assert!(refused(bad_from).contains("sender"));
        // The password never shows in Debug.
        let c = config("smtps://h:465", Some("u"), Some("s3cret"));
        assert!(!format!("{c:?}").contains("s3cret"));
    }

    #[tokio::test]
    async fn messages_are_plain_text_to_one_valid_recipient() {
        let mailer = SmtpMailer::new(&config("smtp://mailpit:1025", None, None)).unwrap();
        let message = mailer
            .message(&Email {
                to: "rina@example.com".to_owned(),
                subject: "Approval\r\nBcc: evil@example.com".to_owned(),
                text: "<b>not html</b>".to_owned(),
            })
            .unwrap();
        let raw = String::from_utf8(message.formatted()).unwrap();
        assert!(raw.contains("Content-Type: text/plain"), "{raw}");
        assert!(!raw.to_ascii_lowercase().contains("text/html"));
        assert!(!raw.contains("\r\nBcc:"), "{raw}");
        assert!(raw.contains("<b>not html</b>"));
        assert!(matches!(
            mailer.message(&Email {
                to: "rina".to_owned(),
                subject: "x".to_owned(),
                text: String::new(),
            }),
            Err(MailError::Address(_))
        ));
    }

    #[tokio::test]
    async fn the_memory_mailer_records_and_can_fail() {
        let m = MemoryMailer::new();
        let email = Email {
            to: "a@example.com".to_owned(),
            subject: "s".to_owned(),
            text: "t".to_owned(),
        };
        m.send(&email).await.unwrap();
        m.fail_for("a@example.com");
        assert!(matches!(m.send(&email).await, Err(MailError::Send(_))));
        m.heal("a@example.com");
        m.send(&email).await.unwrap();
        assert_eq!(m.sent().len(), 2);
    }
}
