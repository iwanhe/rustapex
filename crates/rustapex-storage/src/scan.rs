//! The antivirus hook: every upload is scanned before it is stored, when a scanner is set.

use async_trait::async_trait;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::StorageError;

/// What a scanner found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Clean,
    /// The signature name the scanner reported.
    Infected(String),
}

#[async_trait]
pub trait Scanner: Send + Sync + std::fmt::Debug {
    fn name(&self) -> &'static str;
    /// Scans `bytes`. A scanner that cannot answer is an error: the upload is refused.
    async fn scan(&self, bytes: &[u8]) -> Result<Verdict, StorageError>;
}

/// No scanning (the default when no scanner is configured).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoScanner;

#[async_trait]
impl Scanner for NoScanner {
    fn name(&self) -> &'static str {
        "none"
    }

    async fn scan(&self, _: &[u8]) -> Result<Verdict, StorageError> {
        Ok(Verdict::Clean)
    }
}

/// ClamAV's daemon over TCP (`INSTREAM`), e.g. `clamav:3310`.
#[derive(Debug, Clone)]
pub struct ClamdScanner {
    address: String,
    timeout: std::time::Duration,
}

impl ClamdScanner {
    #[must_use]
    pub fn new(address: impl Into<String>) -> Self {
        Self {
            address: address.into(),
            timeout: std::time::Duration::from_secs(30),
        }
    }

    async fn instream(&self, bytes: &[u8]) -> std::io::Result<String> {
        let mut stream = tokio::net::TcpStream::connect(&self.address).await?;
        stream.write_all(b"zINSTREAM\0").await?;
        for chunk in bytes.chunks(64 * 1024) {
            let len = u32::try_from(chunk.len()).unwrap_or(u32::MAX);
            stream.write_all(&len.to_be_bytes()).await?;
            stream.write_all(chunk).await?;
        }
        stream.write_all(&0u32.to_be_bytes()).await?;
        let mut reply = Vec::new();
        stream.take(4096).read_to_end(&mut reply).await?;
        Ok(String::from_utf8_lossy(&reply)
            .trim_end_matches(['\0', '\n'])
            .to_owned())
    }
}

/// Reads clamd's answer: `stream: OK` or `stream: <signature> FOUND`.
pub(crate) fn verdict(reply: &str) -> Result<Verdict, StorageError> {
    let body = reply.strip_prefix("stream: ").unwrap_or(reply);
    if body == "OK" {
        Ok(Verdict::Clean)
    } else if let Some(name) = body.strip_suffix(" FOUND") {
        Ok(Verdict::Infected(name.to_owned()))
    } else {
        Err(StorageError::Unavailable(format!(
            "the virus scanner answered `{reply}`"
        )))
    }
}

#[async_trait]
impl Scanner for ClamdScanner {
    fn name(&self) -> &'static str {
        "clamav"
    }

    async fn scan(&self, bytes: &[u8]) -> Result<Verdict, StorageError> {
        let reply = tokio::time::timeout(self.timeout, self.instream(bytes))
            .await
            .map_err(|_| StorageError::Unavailable("the virus scanner timed out".to_owned()))?
            .map_err(|e| StorageError::Unavailable(format!("the virus scanner: {e}")))?;
        verdict(&reply)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn reads_clamd_answers() {
        assert_eq!(verdict("stream: OK").unwrap(), Verdict::Clean);
        assert_eq!(
            verdict("stream: Eicar-Test-Signature FOUND").unwrap(),
            Verdict::Infected("Eicar-Test-Signature".into())
        );
        assert!(verdict("INSTREAM size limit exceeded. ERROR").is_err());
    }

    /// A fake clamd: reads the INSTREAM framing and flags content that contains `EICAR`.
    #[tokio::test]
    async fn speaks_instream_and_fails_closed() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = listener.accept().await.unwrap();
                tokio::spawn(async move {
                    let mut cmd = [0u8; 10];
                    s.read_exact(&mut cmd).await.unwrap();
                    assert_eq!(&cmd, b"zINSTREAM\0");
                    let mut data = Vec::new();
                    loop {
                        let mut len = [0u8; 4];
                        s.read_exact(&mut len).await.unwrap();
                        let len = u32::from_be_bytes(len) as usize;
                        if len == 0 {
                            break;
                        }
                        let mut chunk = vec![0u8; len];
                        s.read_exact(&mut chunk).await.unwrap();
                        data.extend(chunk);
                    }
                    let reply: &[u8] = if data.windows(5).any(|w| w == b"EICAR") {
                        b"stream: Eicar-Test-Signature FOUND\0"
                    } else {
                        b"stream: OK\0"
                    };
                    s.write_all(reply).await.unwrap();
                });
            }
        });
        let scanner = ClamdScanner::new(addr);
        let big = vec![b'a'; 200_000];
        assert_eq!(scanner.scan(&big).await.unwrap(), Verdict::Clean);
        assert!(matches!(
            scanner.scan(b"X5O!P%@AP EICAR test").await.unwrap(),
            Verdict::Infected(_)
        ));
        let down = ClamdScanner::new("127.0.0.1:1");
        assert!(
            down.scan(b"x").await.is_err(),
            "an unreachable scanner refuses the upload"
        );
    }
}
