//! CSRF protection for cookie sessions (E07-007).
//!
//! For every state-changing request (anything but GET, HEAD, OPTIONS):
//!
//! 1. **Origin check** (defence in depth): an `Origin` header must name this host or an
//!    origin in `RUSTAPEX_ALLOWED_ORIGINS`; `Sec-Fetch-Site: cross-site` is refused.
//! 2. **Synchronizer token**: when the request carries a session cookie, `X-CSRF-Token`
//!    must equal the token bound to that session ([`rustapex_auth::SessionToken::csrf_token`]).
//!    The token changes whenever the session does (sign-in, rotation).
//!
//! Requests without a session cookie (admin bearer token, sign-in itself) cannot be forged
//! by a browser on another site in a way that uses the victim's session, so step 2 does
//! not apply to them; step 1 still does.

use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::error::ApiError;
use crate::state::AppState;

pub const CSRF_HEADER: &str = "x-csrf-token";

fn is_safe(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

fn origin_allowed(headers: &HeaderMap, allowed: &[String]) -> bool {
    if headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("cross-site"))
    {
        return false;
    }
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        // Non-browser clients and same-origin navigations in older browsers send none.
        return true;
    };
    let origin = origin.trim_end_matches('/');
    if allowed
        .iter()
        .any(|a| a.trim_end_matches('/').eq_ignore_ascii_case(origin))
    {
        return true;
    }
    // Same host: compare the origin's authority with the Host header.
    let authority = origin.split_once("://").map_or("", |(_, rest)| rest);
    headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|host| !authority.is_empty() && host.eq_ignore_ascii_case(authority))
}

/// Middleware enforcing the rules above.
pub async fn protect(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if is_safe(request.method()) {
        return next.run(request).await;
    }
    let headers = request.headers();
    if !origin_allowed(headers, &state.security().allowed_origins) {
        return ApiError::CsrfFailed("cross-origin request refused".to_owned()).into_response();
    }
    if request.uri().path() != "/api/v1/auth/login"
        && let Some(token) = crate::routes::auth::session_token(headers)
    {
        let presented = headers
            .get(CSRF_HEADER)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        if !token.verify_csrf(presented) {
            return ApiError::CsrfFailed("missing or invalid CSRF token".to_owned())
                .into_response();
        }
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use axum::http::HeaderValue;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, HeaderValue::from_static(v));
        }
        h
    }

    #[test]
    fn origin_rules() {
        let allowed = vec!["https://apps.example.com".to_owned()];
        assert!(origin_allowed(&headers(&[]), &allowed));
        assert!(origin_allowed(
            &headers(&[
                ("origin", "http://localhost:8080"),
                ("host", "localhost:8080")
            ]),
            &allowed
        ));
        assert!(origin_allowed(
            &headers(&[("origin", "https://apps.example.com"), ("host", "api:8080")]),
            &allowed
        ));
        assert!(!origin_allowed(
            &headers(&[
                ("origin", "https://evil.example"),
                ("host", "localhost:8080")
            ]),
            &allowed
        ));
        assert!(!origin_allowed(
            &headers(&[("origin", "null"), ("host", "localhost")]),
            &allowed
        ));
        assert!(!origin_allowed(
            &headers(&[("sec-fetch-site", "cross-site")]),
            &allowed
        ));
    }
}
