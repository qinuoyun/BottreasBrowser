use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use bottreas_core::Error;
use serde_json::json;

pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into() }
    }
}

impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        let status = match &error {
            Error::NotFound(_) => StatusCode::NOT_FOUND,
            Error::Conflict(_) => StatusCode::CONFLICT,
            Error::Invalid(_) => StatusCode::BAD_REQUEST,
            Error::Proxy(_) | Error::Browser(_) => StatusCode::BAD_GATEWAY,
            Error::KernelMissing => StatusCode::SERVICE_UNAVAILABLE,
            Error::Network(_) | Error::PortInUse(_) => StatusCode::INTERNAL_SERVER_ERROR,
            Error::Secret(_) | Error::Db(_) | Error::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Self::new(status, error.code(), error.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = json!({"error": {"code": self.code, "message": self.message}});
        (self.status, Json(body)).into_response()
    }
}
