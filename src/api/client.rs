use crate::error::{Error, Result};
use serde_json::Value;
use std::time::Duration;

pub const BASE_URL: &str = "https://sca.ncell.com.np/adl/et/telco/selfcare/ncell/api";

#[derive(Clone)]
pub struct Client {
    http: reqwest::blocking::Client,
    base_url: String,
    loyalty_base_url: String,
    pub(super) config_cache: std::sync::Arc<
        std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, Value)>>,
    >,
}

impl Client {
    pub fn new() -> Result<Self> {
        Self::with_urls(BASE_URL, super::LOYALTY_BASE_URL)
    }

    /// Custom origins are intended for local integration tests. The CLI always uses BASE_URL.
    pub fn with_base_url(base_url: &str) -> Result<Self> {
        Self::with_urls(base_url, base_url)
    }

    pub fn with_urls(base_url: &str, loyalty_base_url: &str) -> Result<Self> {
        let http = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(45))
            .timeout(Duration::from_secs(90))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(Error::from_http)?;
        Ok(Self {
            http,
            base_url: base_url.trim_end_matches('/').into(),
            loyalty_base_url: loyalty_base_url.trim_end_matches('/').into(),
            config_cache: Default::default(),
        })
    }

    pub(super) fn loyalty_url(&self, path: &str) -> String {
        format!("{}{path}", self.loyalty_base_url)
    }

    /// Raw POST: transport and HTTP-level failures become errors, but the
    /// Ncell envelope (`responseCode`) is left for the caller to judge.
    /// Non-JSON error pages (e.g. a 502 HTML page) report their HTTP status
    /// instead of a misleading "invalid response".
    pub(crate) fn post_raw(
        &self,
        path: &str,
        body: &Value,
        token: Option<&str>,
    ) -> Result<(u16, Value)> {
        let mut request = self
            .http
            .post(format!("{}{path}", self.base_url))
            .json(body);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().map_err(Error::from_http)?;
        decode_json_response(response)
    }

    pub(crate) fn get_raw(&self, path: &str, token: Option<&str>) -> Result<(u16, Value)> {
        let mut request = self.http.get(format!("{}{path}", self.base_url));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().map_err(Error::from_http)?;
        decode_json_response(response)
    }

    pub(crate) fn post(&self, path: &str, body: &Value, token: Option<&str>) -> Result<Value> {
        let (status, value) = self.post_raw(path, body, token)?;
        let header = &value["responseHeader"];
        let code = &header["responseCode"];
        if !(200..300).contains(&status) || (code != "200" && code != 200) {
            return Err(api_error(status, value));
        }
        Ok(value)
    }

    /// POST variant for endpoints whose success envelope returns `"00"` or `null`
    /// alongside `"200"` on HTTP 2xx.
    pub(crate) fn post_accepting(
        &self,
        path: &str,
        body: &Value,
        token: Option<&str>,
        allow_null_code: bool,
    ) -> Result<Value> {
        let (status, value) = self.post_raw(path, body, token)?;
        let code = &value["responseHeader"]["responseCode"];
        let code_ok = code == "200"
            || code == 200
            || code == "00"
            || code == 0
            || (allow_null_code && code.is_null());
        if !(200..300).contains(&status) || !code_ok {
            return Err(api_error(status, value));
        }
        Ok(value)
    }

    pub(crate) fn external_json(
        &self,
        method: reqwest::Method,
        url: &str,
        token: Option<&str>,
        headers: &[(&str, &str)],
        form_body: Option<&str>,
        json_body: Option<&Value>,
    ) -> Result<(u16, Value)> {
        let mut request = self.http.request(method, url);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        for &(name, value) in headers {
            request = request.header(name, value);
        }
        if let Some(form) = form_body {
            request = request
                .header(
                    reqwest::header::CONTENT_TYPE,
                    "application/x-www-form-urlencoded",
                )
                .body(form.to_owned());
        } else if let Some(body) = json_body {
            request = request.json(body);
        }
        let response = request.send().map_err(Error::from_http)?;
        decode_json_response(response)
    }
}

fn decode_json_response(response: reqwest::blocking::Response) -> Result<(u16, Value)> {
    let status = response.status().as_u16();
    let bytes = response.bytes().map_err(Error::from_http)?;
    if bytes.is_empty() && (200..300).contains(&status) {
        return Ok((status, Value::Object(Default::default())));
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| {
        if (200..300).contains(&status) {
            Error::InvalidResponse
        } else {
            Error::Api {
                status,
                code: format!("HTTP{status}"),
                response: Box::new(Value::Null),
            }
        }
    })?;
    Ok((status, value))
}

/// Build the shared rejection error: HTTP status plus the short envelope code.
/// Only short alphanumeric codes are exposed, never arbitrary server text or tokens.
pub(super) fn api_error(status: u16, value: Value) -> Error {
    let header = &value["responseHeader"];
    let code = &header["responseCode"];
    let detail = header["responseDescDisplay"].as_str().filter(|s| {
        (6..=12).contains(&s.len()) && {
            let (prefix, digits) = s.as_bytes().split_at(s.len() - 4);
            prefix.iter().all(u8::is_ascii_uppercase) && digits.iter().all(u8::is_ascii_digit)
        }
    });
    let code = detail
        .map(str::to_owned)
        .or_else(|| match code {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .filter(|s| s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or_else(|| "unknown".into());
    Error::Api {
        status,
        code,
        response: Box::new(value),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/api_client.rs"]
mod tests;
