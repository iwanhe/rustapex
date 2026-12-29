//! An S3-compatible bucket (AWS S3, MinIO, …), signed with AWS Signature Version 4.

use async_trait::async_trait;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

use crate::{Storage, StorageError, check_key};

/// Where the bucket is and how to sign for it.
#[derive(Clone)]
pub struct S3Config {
    /// `https://s3.eu-central-1.amazonaws.com` or a MinIO address such as `http://minio:9000`.
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    /// `endpoint/bucket/key` (MinIO, the default) instead of `bucket.endpoint/key`.
    pub path_style: bool,
    /// Objects are stored under `prefix/` (empty: the bucket's root).
    pub prefix: String,
}

impl std::fmt::Debug for S3Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Config")
            .field("endpoint", &self.endpoint)
            .field("bucket", &self.bucket)
            .field("region", &self.region)
            .field("path_style", &self.path_style)
            .field("prefix", &self.prefix)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct S3Storage {
    config: S3Config,
    base: url::Url,
    client: reqwest::Client,
}

impl S3Storage {
    pub fn new(config: S3Config) -> Result<Self, StorageError> {
        let mut base = url::Url::parse(&config.endpoint)
            .map_err(|e| StorageError::Config(format!("RUSTAPEX_S3_ENDPOINT: {e}")))?;
        if !matches!(base.scheme(), "https" | "http") || base.host_str().is_none() {
            return Err(StorageError::Config(
                "RUSTAPEX_S3_ENDPOINT must be an http(s) address".to_owned(),
            ));
        }
        let bucket_ok = (3..=63).contains(&config.bucket.len())
            && config
                .bucket
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.');
        if !bucket_ok {
            return Err(StorageError::Config(format!(
                "`{}` is not an S3 bucket name",
                config.bucket
            )));
        }
        if config.access_key_id.is_empty() || config.secret_access_key.is_empty() {
            return Err(StorageError::Config(
                "RUSTAPEX_S3_ACCESS_KEY_ID and RUSTAPEX_S3_SECRET_ACCESS_KEY are required"
                    .to_owned(),
            ));
        }
        if !config.path_style {
            let host = format!("{}.{}", config.bucket, base.host_str().unwrap_or_default());
            base.set_host(Some(&host))
                .map_err(|e| StorageError::Config(format!("RUSTAPEX_S3_ENDPOINT: {e}")))?;
        }
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| StorageError::Config(e.to_string()))?;
        Ok(Self {
            config,
            base,
            client,
        })
    }

    fn path(&self, key: &str) -> Result<String, StorageError> {
        check_key(key)?;
        let prefix = self.config.prefix.trim_matches('/');
        let object = if prefix.is_empty() {
            key.to_owned()
        } else {
            format!("{prefix}/{key}")
        };
        Ok(if self.config.path_style {
            format!("/{}/{object}", self.config.bucket)
        } else {
            format!("/{object}")
        })
    }

    async fn send(
        &self,
        method: reqwest::Method,
        key: &str,
        body: Vec<u8>,
        content_type: Option<&str>,
    ) -> Result<reqwest::Response, StorageError> {
        let path = self.path(key)?;
        let mut url = self.base.clone();
        url.set_path(&path);
        let host = match url.port() {
            Some(port) => format!("{}:{port}", url.host_str().unwrap_or_default()),
            None => url.host_str().unwrap_or_default().to_owned(),
        };
        let now = time::OffsetDateTime::now_utc();
        let signed = sign(
            &Request {
                method: method.as_str(),
                path: &path,
                host: &host,
                payload_sha256: &hex::encode(Sha256::digest(&body)),
                extra: &[],
            },
            &self.config,
            now,
        );
        let mut req = self
            .client
            .request(method, url)
            .header("x-amz-date", &signed.amz_date)
            .header("x-amz-content-sha256", &signed.payload_sha256)
            .header("authorization", &signed.authorization);
        if let Some(ct) = content_type {
            req = req.header("content-type", ct);
        }
        req.body(body)
            .send()
            .await
            .map_err(|e| StorageError::Unavailable(format!("S3 request failed: {e}")))
    }
}

fn status_error(status: reqwest::StatusCode) -> StorageError {
    match status.as_u16() {
        404 => StorageError::NotFound,
        401 | 403 => StorageError::Config(format!("S3 refused the credentials ({status})")),
        _ => StorageError::Unavailable(format!("S3 answered {status}")),
    }
}

#[async_trait]
impl Storage for S3Storage {
    fn kind(&self) -> &'static str {
        "s3"
    }

    async fn put(&self, key: &str, bytes: Vec<u8>, content_type: &str) -> Result<(), StorageError> {
        let res = self
            .send(reqwest::Method::PUT, key, bytes, Some(content_type))
            .await?;
        if res.status().is_success() {
            Ok(())
        } else {
            Err(status_error(res.status()))
        }
    }

    async fn get(&self, key: &str) -> Result<Vec<u8>, StorageError> {
        let res = self
            .send(reqwest::Method::GET, key, Vec::new(), None)
            .await?;
        if !res.status().is_success() {
            return Err(status_error(res.status()));
        }
        res.bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| StorageError::Unavailable(format!("S3 download failed: {e}")))
    }

    async fn delete(&self, key: &str) -> Result<(), StorageError> {
        let res = self
            .send(reqwest::Method::DELETE, key, Vec::new(), None)
            .await?;
        if res.status().is_success() || res.status() == reqwest::StatusCode::NOT_FOUND {
            Ok(())
        } else {
            Err(status_error(res.status()))
        }
    }
}

// --- Signature Version 4 ------------------------------------------------------------------

pub(crate) struct Request<'a> {
    pub method: &'a str,
    /// Already URI-encoded (keys are ids, so nothing needs encoding).
    pub path: &'a str,
    pub host: &'a str,
    pub payload_sha256: &'a str,
    /// More headers to sign (lower-case names), e.g. `range`.
    pub extra: &'a [(&'a str, &'a str)],
}

pub(crate) struct Signed {
    pub amz_date: String,
    pub payload_sha256: String,
    pub authorization: String,
}

fn hmac(key: &[u8], data: &str) -> Vec<u8> {
    // HMAC takes a key of any length.
    let mut mac = Hmac::<Sha256>::new_from_slice(key).unwrap_or_else(|_| unreachable!());
    mac.update(data.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

pub(crate) fn sign(req: &Request<'_>, config: &S3Config, now: time::OffsetDateTime) -> Signed {
    let date = format!(
        "{:04}{:02}{:02}",
        now.year(),
        u8::from(now.month()),
        now.day()
    );
    let amz_date = format!(
        "{date}T{:02}{:02}{:02}Z",
        now.hour(),
        now.minute(),
        now.second()
    );
    let mut headers: Vec<(&str, &str)> = vec![
        ("host", req.host),
        ("x-amz-content-sha256", req.payload_sha256),
        ("x-amz-date", &amz_date),
    ];
    headers.extend_from_slice(req.extra);
    headers.sort_by_key(|(name, _)| *name);
    let canonical_headers: String = headers
        .iter()
        .map(|(n, v)| format!("{n}:{}\n", v.trim()))
        .collect();
    let signed_headers = headers
        .iter()
        .map(|(n, _)| *n)
        .collect::<Vec<_>>()
        .join(";");
    let canonical = format!(
        "{}\n{}\n\n{canonical_headers}\n{signed_headers}\n{}",
        req.method, req.path, req.payload_sha256
    );
    let scope = format!("{date}/{}/s3/aws4_request", config.region);
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        hex::encode(Sha256::digest(canonical.as_bytes()))
    );
    let key = hmac(
        &hmac(
            &hmac(
                &hmac(
                    format!("AWS4{}", config.secret_access_key).as_bytes(),
                    &date,
                ),
                &config.region,
            ),
            "s3",
        ),
        "aws4_request",
    );
    let signature = hex::encode(hmac(&key, &to_sign));
    Signed {
        authorization: format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
            config.access_key_id
        ),
        amz_date,
        payload_sha256: req.payload_sha256.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn config() -> S3Config {
        S3Config {
            endpoint: "https://s3.amazonaws.com".into(),
            bucket: "examplebucket".into(),
            region: "us-east-1".into(),
            access_key_id: "AKIAIOSFODNN7EXAMPLE".into(),
            secret_access_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
            path_style: false,
            prefix: String::new(),
        }
    }

    /// The GET Object example of the AWS Signature Version 4 documentation.
    #[test]
    fn signs_like_the_aws_documentation() {
        let now = time::macros::datetime!(2013-05-24 00:00:00 UTC);
        let signed = sign(
            &Request {
                method: "GET",
                path: "/test.txt",
                host: "examplebucket.s3.amazonaws.com",
                payload_sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
                extra: &[("range", "bytes=0-9")],
            },
            &config(),
            now,
        );
        assert_eq!(signed.amz_date, "20130524T000000Z");
        assert_eq!(
            signed.authorization,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, \
             SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, \
             Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
    }

    #[test]
    fn configuration_is_checked_and_secrets_are_not_printed() {
        let mut bad = config();
        bad.bucket = "Bad_Bucket".into();
        assert!(S3Storage::new(bad).is_err());
        let mut bad = config();
        bad.endpoint = "ftp://example.com".into();
        assert!(S3Storage::new(bad).is_err());
        let mut bad = config();
        bad.secret_access_key = String::new();
        assert!(S3Storage::new(bad).is_err());
        let debug = format!("{:?}", config());
        assert!(
            !debug.contains("EXAMPLEKEY") && !debug.contains("AKIA"),
            "{debug}"
        );

        let mut minio = config();
        minio.endpoint = "http://minio:9000".into();
        minio.path_style = true;
        minio.prefix = "/files/".into();
        let s3 = S3Storage::new(minio).unwrap();
        let key = uuid::Uuid::new_v4().to_string();
        assert_eq!(
            s3.path(&key).unwrap(),
            format!("/examplebucket/files/{key}")
        );
        assert!(s3.path("../x").is_err());
    }
}
