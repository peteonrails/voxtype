//! OpenAI-style error responses.
//!
//! Every failure is `{"error": {"message", "type", "param", "code"}}` with
//! the HTTP status OpenAI would use, so SDKs raise their usual exception
//! types (`BadRequestError`, `RateLimitError`, `InternalServerError`) and
//! retry 429 and 5xx on their own.

use hyper::StatusCode;
use serde_json::json;

/// An error the API returns to the client.
#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    pub status: StatusCode,
    pub message: String,
    /// OpenAI's `type`: `invalid_request_error` or `server_error`.
    pub kind: &'static str,
    /// The form field at fault, if one is.
    pub param: Option<&'static str>,
    /// A stable machine-readable code. See the module docs of `stt_api`.
    pub code: &'static str,
    /// Seconds for the `Retry-After` header.
    pub retry_after: Option<u64>,
}

impl ApiError {
    pub fn invalid(
        param: Option<&'static str>,
        code: &'static str,
        message: impl Into<String>,
    ) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
            kind: "invalid_request_error",
            param,
            code,
            retry_after: None,
        }
    }

    pub fn with_status(mut self, status: StatusCode) -> Self {
        self.status = status;
        self
    }

    pub fn server(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            kind: "server_error",
            param: None,
            code,
            retry_after: None,
        }
    }

    pub fn retry_after(mut self, secs: u64) -> Self {
        self.retry_after = Some(secs);
        self
    }

    pub fn body(&self) -> String {
        json!({
            "error": {
                "message": self.message,
                "type": self.kind,
                "param": self.param,
                "code": self.code,
            }
        })
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_has_openai_shape() {
        let err = ApiError::invalid(Some("language"), "invalid_language_format", "bad");
        let value: serde_json::Value = serde_json::from_str(&err.body()).unwrap();
        assert_eq!(value["error"]["message"], "bad");
        assert_eq!(value["error"]["type"], "invalid_request_error");
        assert_eq!(value["error"]["param"], "language");
        assert_eq!(value["error"]["code"], "invalid_language_format");
        assert_eq!(err.status, StatusCode::BAD_REQUEST);

        let err = ApiError::server(StatusCode::SERVICE_UNAVAILABLE, "busy", "later").retry_after(2);
        let value: serde_json::Value = serde_json::from_str(&err.body()).unwrap();
        assert!(value["error"]["param"].is_null());
        assert_eq!(value["error"]["type"], "server_error");
        assert_eq!(err.retry_after, Some(2));
    }
}
