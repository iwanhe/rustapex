pub mod ai;
pub(crate) mod app_jobs;
pub mod applications;
pub mod attributes;
pub mod audit;
pub mod auth;
pub mod deployments;
pub mod files;
pub mod form;
pub mod grid;
pub mod health;
pub mod jobs;
mod lov;
pub mod plugins;
mod preview;
mod report_settings;
pub mod rest;
pub mod roles;
pub mod runtime;
pub mod tokens;
pub mod webhooks;
mod workflow;

use crate::error::ApiError;

pub async fn not_found() -> ApiError {
    ApiError::NotFound("route not found".to_owned())
}
