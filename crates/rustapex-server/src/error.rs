use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use rustapex_metadata::{Issue, ValidationError};
use serde::Serialize;

/// Error returned by every handler; rendered as `{"error": {...}}`.
#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    /// The resource exists but does not offer this method (405).
    #[error("{0}")]
    MethodNotAllowed(String),
    /// An `If-Match` precondition did not hold: the resource changed since the caller read it.
    #[error("{0}")]
    PreconditionFailed(String),
    #[error("{0}")]
    BadRequest(String),
    #[error("metadata validation failed")]
    Invalid(Vec<Issue>),
    #[error("missing or invalid credentials")]
    Unauthorized,
    #[error("{0}")]
    UnsupportedMediaType(String),
    #[error("{0}")]
    AuthenticationRequired(String),
    #[error("{0}")]
    DatasourceUnavailable(String),
    /// Signed in, but not allowed (403).
    #[error("{0}")]
    Forbidden(String),
    /// A write sent from the Builder's draft preview, which never writes (403, #132).
    #[error("{0}")]
    PreviewReadOnly(String),
    /// Missing or wrong CSRF token, or a cross-origin state-changing request (403).
    #[error("{0}")]
    CsrfFailed(String),
    /// Generic sign-in failure: never says whether the user exists or is disabled.
    #[error("invalid username or password")]
    InvalidCredentials,
    #[error("too many requests; try again in {retry_after} seconds")]
    TooManyRequests { retry_after: u64 },
    /// The environment takes metadata changes only through approved deployments (409).
    #[error("{0}")]
    ProtectedEnvironment(String),
    /// A deployment package is malformed or was changed after it was built (422).
    #[error("{0}")]
    InvalidPackage(String),
    /// A deployment stopped: a script failed or the data model cannot take the package (422).
    #[error("{0}")]
    DeploymentFailed(String),
    /// Submitted page items failed validation (422); nothing was written.
    #[error("some items are not valid")]
    ValidationFailed(Vec<ItemError>),
    /// AI is not configured, or its provider failed or timed out (503, E13-001).
    #[error("{0}")]
    AiUnavailable(String),
    /// The AI model declined the request (422, E13-001).
    #[error("{0}")]
    AiRefused(String),
    #[error("internal server error")]
    Internal(#[source] anyhow::Error),
}

/// One item that failed validation, as sent to the client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ItemError {
    /// Qualified item name, e.g. `P10_AMOUNT`.
    pub item: String,
    /// The failing validation's id, or `invalid_value`.
    pub validation: String,
    pub message: String,
    /// Editable grids (E06-010): the batch entry (`insert`, `update`, `delete`) and its
    /// index; the item is then the column name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<rustapex_data::GridRow>,
}

impl ApiError {
    fn status_and_code(&self) -> (StatusCode, &'static str) {
        match self {
            Self::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
            Self::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            Self::MethodNotAllowed(_) => (StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed"),
            Self::PreconditionFailed(_) => (StatusCode::PRECONDITION_FAILED, "precondition_failed"),
            Self::BadRequest(_) => (StatusCode::BAD_REQUEST, "bad_request"),
            Self::Invalid(_) => (StatusCode::UNPROCESSABLE_ENTITY, "invalid_metadata"),
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            Self::UnsupportedMediaType(_) => {
                (StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type")
            }
            Self::AuthenticationRequired(_) => {
                (StatusCode::UNAUTHORIZED, "authentication_required")
            }
            Self::DatasourceUnavailable(_) => {
                (StatusCode::SERVICE_UNAVAILABLE, "datasource_unavailable")
            }
            Self::Forbidden(_) => (StatusCode::FORBIDDEN, "forbidden"),
            Self::CsrfFailed(_) => (StatusCode::FORBIDDEN, "csrf_failed"),
            Self::PreviewReadOnly(_) => (StatusCode::FORBIDDEN, "preview_read_only"),
            Self::InvalidCredentials => (StatusCode::UNAUTHORIZED, "invalid_credentials"),
            Self::TooManyRequests { .. } => (StatusCode::TOO_MANY_REQUESTS, "too_many_requests"),
            Self::ValidationFailed(_) => (StatusCode::UNPROCESSABLE_ENTITY, "validation_failed"),
            Self::ProtectedEnvironment(_) => (StatusCode::CONFLICT, "protected_environment"),
            Self::InvalidPackage(_) => (StatusCode::UNPROCESSABLE_ENTITY, "invalid_package"),
            Self::DeploymentFailed(_) => (StatusCode::UNPROCESSABLE_ENTITY, "deployment_failed"),
            Self::AiUnavailable(_) => (StatusCode::SERVICE_UNAVAILABLE, "ai_unavailable"),
            Self::AiRefused(_) => (StatusCode::UNPROCESSABLE_ENTITY, "ai_refused"),
            Self::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        }
    }
}

#[derive(Serialize)]
struct Body<'a> {
    error: ErrorBody<'a>,
}

#[derive(Serialize)]
struct ErrorBody<'a> {
    code: &'a str,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    issues: Option<&'a [Issue]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    items: Option<&'a [ItemError]>,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = self.status_and_code();
        if let Self::Internal(err) = &self {
            // Full detail goes to the log only; the client gets a generic message.
            tracing::error!(error = ?err, "request failed");
        }
        let issues = match &self {
            Self::Invalid(issues) => Some(issues.as_slice()),
            _ => None,
        };
        let items = match &self {
            Self::ValidationFailed(items) => Some(items.as_slice()),
            _ => None,
        };
        let mut response = (
            status,
            Json(Body {
                error: ErrorBody {
                    code,
                    message: self.to_string(),
                    issues,
                    items,
                },
            }),
        )
            .into_response();
        if let Self::TooManyRequests { retry_after } = &self
            && let Ok(v) = axum::http::HeaderValue::from_str(&retry_after.to_string())
        {
            response
                .headers_mut()
                .insert(axum::http::header::RETRY_AFTER, v);
        }
        if status == StatusCode::UNAUTHORIZED {
            response.headers_mut().insert(
                axum::http::header::WWW_AUTHENTICATE,
                axum::http::HeaderValue::from_static("Bearer"),
            );
        }
        response
    }
}

impl From<ValidationError> for ApiError {
    fn from(value: ValidationError) -> Self {
        Self::Invalid(value.issues)
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(value: sqlx::Error) -> Self {
        Self::Internal(value.into())
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

impl From<rustapex_data::DataError> for ApiError {
    fn from(value: rustapex_data::DataError) -> Self {
        use rustapex_data::DataError as E;
        match value {
            E::NotAllowed(_) | E::InvalidValue { .. } => Self::BadRequest(value.to_string()),
            E::NotFound => Self::NotFound(value.to_string()),
            E::RowDenied => Self::Forbidden(value.to_string()),
            E::Conflict(_) => Self::Conflict(
                "someone else changed this record since you opened it; reload it and apply your change again"
                    .to_owned(),
            ),
            E::Database(rustapex_db::DatabaseError::Constraint { kind, .. }) => Self::Conflict(
                format!("the change was refused by a {kind} constraint in the database"),
            ),
            E::Database(
                rustapex_db::DatabaseError::Unavailable(_) | rustapex_db::DatabaseError::Timeout,
            ) => {
                Self::DatasourceUnavailable("the datasource is unavailable or too slow".to_owned())
            }
            other => Self::Internal(anyhow::Error::new(other)),
        }
    }
}

impl From<crate::datasources::DatasourceError> for ApiError {
    fn from(value: crate::datasources::DatasourceError) -> Self {
        Self::DatasourceUnavailable(value.to_string())
    }
}
