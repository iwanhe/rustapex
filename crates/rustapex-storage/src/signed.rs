//! Short-lived signed download links: `…/files/{id}?expires=…&signature=…`.

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

/// A link's expiry (Unix seconds) and signature (hex).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedLink {
    pub expires: i64,
    pub signature: String,
}

/// Signs and checks download links with a server secret. Every replica needs the same
/// secret (`RUSTAPEX_FILE_LINK_SECRET`) to accept the others' links.
#[derive(Clone)]
pub struct LinkSigner {
    key: Vec<u8>,
    ttl: time::Duration,
}

impl std::fmt::Debug for LinkSigner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LinkSigner")
            .field("ttl", &self.ttl)
            .finish_non_exhaustive()
    }
}

impl LinkSigner {
    /// A signer with `secret` (at least 32 bytes) and links valid for `ttl`.
    pub fn new(secret: &[u8], ttl: std::time::Duration) -> Result<Self, crate::StorageError> {
        if secret.len() < 32 {
            return Err(crate::StorageError::Config(
                "RUSTAPEX_FILE_LINK_SECRET needs at least 32 bytes".to_owned(),
            ));
        }
        Ok(Self {
            key: secret.to_vec(),
            ttl: time::Duration::try_from(ttl).unwrap_or(time::Duration::minutes(5)),
        })
    }

    /// A signer with a random secret: links are valid on this server process only.
    #[must_use]
    pub fn random(ttl: std::time::Duration) -> Self {
        let mut key = uuid::Uuid::new_v4().as_bytes().to_vec();
        key.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
        Self {
            key,
            ttl: time::Duration::try_from(ttl).unwrap_or(time::Duration::minutes(5)),
        }
    }

    fn mac(&self, file: &uuid::Uuid, expires: i64) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).unwrap_or_else(|_| unreachable!());
        mac.update(format!("rustapex-file\n{file}\n{expires}").as_bytes());
        mac
    }

    /// A link for `file`, valid from `now` for the signer's time to live.
    #[must_use]
    pub fn sign(&self, file: &uuid::Uuid, now: time::OffsetDateTime) -> SignedLink {
        let expires = (now + self.ttl).unix_timestamp();
        SignedLink {
            expires,
            signature: hex::encode(self.mac(file, expires).finalize().into_bytes()),
        }
    }

    /// Whether the link for `file` is genuine and has not expired at `now`.
    #[must_use]
    pub fn verify(
        &self,
        file: &uuid::Uuid,
        expires: i64,
        signature: &str,
        now: time::OffsetDateTime,
    ) -> bool {
        if expires < now.unix_timestamp() {
            return false;
        }
        let Ok(bytes) = hex::decode(signature) else {
            return false;
        };
        self.mac(file, expires).verify_slice(&bytes).is_ok()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn links_expire_and_cannot_be_moved_to_another_file() {
        let signer = LinkSigner::new(&[7u8; 32], std::time::Duration::from_secs(300)).unwrap();
        let file = uuid::Uuid::new_v4();
        let now = time::OffsetDateTime::now_utc();
        let link = signer.sign(&file, now);
        assert!(signer.verify(&file, link.expires, &link.signature, now));
        assert!(!signer.verify(&uuid::Uuid::new_v4(), link.expires, &link.signature, now));
        assert!(
            !signer.verify(&file, link.expires + 1, &link.signature, now),
            "expiry is signed"
        );
        assert!(!signer.verify(
            &file,
            link.expires,
            &link.signature,
            now + time::Duration::minutes(6)
        ));
        assert!(!signer.verify(&file, link.expires, "zz", now));
        let other = LinkSigner::new(&[8u8; 32], std::time::Duration::from_secs(300)).unwrap();
        assert!(!other.verify(&file, link.expires, &link.signature, now));
        assert!(LinkSigner::new(b"short", std::time::Duration::from_secs(1)).is_err());
        assert!(!format!("{signer:?}").contains("7, 7"));
    }
}
