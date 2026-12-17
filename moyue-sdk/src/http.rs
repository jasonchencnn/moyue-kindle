use std::fs::File;
use std::time::Duration;

use inkread_core::sync::{HttpRequest, HttpResponse};
use serde::{de::DeserializeOwned, Serialize};
use ureq::http::{Request, Response, Uri};

use crate::{SdkError, SdkResult};

const MAX_JSON_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ERROR_BYTES: u64 = 1024;

#[cfg(test)]
type MockTransport = dyn Fn(HttpRequest) -> SdkResult<HttpResponse> + Send + Sync;

pub(crate) struct HttpClient {
    agent: ureq::Agent,
    #[cfg(test)]
    pub(crate) mock: Option<Box<MockTransport>>,
}

impl HttpClient {
    pub(crate) fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_global(Some(Duration::from_secs(120)))
            .build();
        Self {
            agent: config.into(),
            #[cfg(test)]
            mock: None,
        }
    }

    pub(crate) fn send(&self, request: HttpRequest) -> SdkResult<HttpResponse> {
        #[cfg(test)]
        if let Some(mock) = &self.mock {
            return mock(request);
        }

        let mut builder = Request::builder()
            .method(request.method.as_str())
            .uri(&request.url);
        for (name, value) in &request.headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        let request = builder
            .body(request.body)
            .map_err(|_| SdkError::Invalid("invalid HTTP request".into()))?;
        let mut response = self.agent.run(request).map_err(network_error)?;
        let status = response.status().as_u16();
        // Only inspect a small forbidden response for the recognized quota error.
        let body = if response.status().is_success() {
            response
                .body_mut()
                .with_config()
                .limit(MAX_JSON_BYTES)
                .read_to_vec()
                .map_err(network_error)?
        } else if status == 403 {
            forbidden_body(&mut response)
        } else {
            Vec::new()
        };
        Ok(HttpResponse::new(status, body))
    }

    pub(crate) fn upload(&self, url: &str, file: File, size: u64) -> SdkResult<()> {
        validate_url(url)?;
        #[cfg(test)]
        if let Some(mock) = &self.mock {
            use std::io::Read;

            let mut data = Vec::new();
            (&file).read_to_end(&mut data)?;
            let request = HttpRequest::new("PUT", url)
                .with_header("Content-Length", size.to_string())
                .with_body(data);
            let response = mock(request)?;
            return check_response(response.status, &response.body);
        }
        let mut response = self
            .agent
            .put(url)
            .header("Content-Length", size.to_string())
            .header("Content-Type", "application/octet-stream")
            .send(file)
            .map_err(network_error)?;
        let status = response.status().as_u16();
        if status == 403 {
            return check_response(status, &forbidden_body(&mut response));
        }
        check_status(status)
    }

    pub(crate) fn download(&self, url: &str) -> SdkResult<Response<ureq::Body>> {
        validate_url(url)?;
        #[cfg(test)]
        if let Some(mock) = &self.mock {
            let response = mock(HttpRequest::new("GET", url))?;
            check_status(response.status)?;
            return Ok(Response::new(ureq::Body::builder().data(response.body)));
        }
        let response = self
            .agent
            .get(url)
            .header("Accept-Encoding", "identity")
            .call()
            .map_err(network_error)?;
        check_status(response.status().as_u16())?;
        Ok(response)
    }
}

pub(crate) fn json_post(url: String, body: &impl Serialize) -> SdkResult<HttpRequest> {
    Ok(HttpRequest::new("POST", url)
        .with_header("Content-Type", "application/json")
        .with_body(serde_json::to_vec(body)?))
}

pub(crate) fn bearer(request: HttpRequest, token: &str) -> HttpRequest {
    request.with_header("Authorization", format!("Bearer {token}"))
}

pub(crate) fn json_response<T: DeserializeOwned>(response: HttpResponse) -> SdkResult<T> {
    check_response(response.status, &response.body)?;
    serde_json::from_slice(&response.body).map_err(|error| {
        SdkError::Data(format!(
            "invalid response JSON at line {}, column {}",
            error.line(),
            error.column()
        ))
    })
}

fn forbidden_body(response: &mut Response<ureq::Body>) -> Vec<u8> {
    response
        .body_mut()
        .with_config()
        .limit(MAX_ERROR_BYTES)
        .read_to_vec()
        .unwrap_or_default()
}

fn check_response(status: u16, body: &[u8]) -> SdkResult<()> {
    #[derive(serde::Deserialize)]
    struct ApiError<'a> {
        error: &'a str,
    }

    if status == 403
        && serde_json::from_slice::<ApiError<'_>>(body)
            .is_ok_and(|error| error.error == "Insufficient storage quota")
    {
        return Err(SdkError::InsufficientStorageQuota);
    }
    check_status(status)
}

pub(crate) fn check_status(status: u16) -> SdkResult<()> {
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(SdkError::HttpStatus(status))
    }
}

pub(crate) fn validate_base(base: &str) -> SdkResult<String> {
    let base = base.trim().trim_end_matches('/');
    let uri = validate_url(base)?;
    if uri.query().is_some() || base.contains('#') {
        return Err(SdkError::Invalid(
            "base URLs must omit query parameters and fragments".into(),
        ));
    }
    Ok(base.to_string())
}

fn validate_url(url: &str) -> SdkResult<Uri> {
    let uri: Uri = url
        .parse()
        .map_err(|_| SdkError::Invalid("invalid server URL".into()))?;
    let allowed = match (uri.scheme_str(), uri.host()) {
        (Some("https"), Some(_)) => true,
        (Some("http"), Some(host)) => {
            host.eq_ignore_ascii_case("localhost")
                || host
                    .trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        }
        _ => false,
    };
    if !allowed
        || uri
            .authority()
            .is_some_and(|authority| authority.as_str().contains('@'))
        || url.contains('#')
    {
        return Err(SdkError::Invalid(
            "server URLs require HTTPS or loopback HTTP without embedded credentials".into(),
        ));
    }
    Ok(uri)
}

fn network_error(error: ureq::Error) -> SdkError {
    // ureq errors may include a presigned URL.
    if matches!(error, ureq::Error::Timeout(_)) {
        SdkError::Network("HTTP request timed out".into())
    } else {
        SdkError::Network("HTTP transfer failed".into())
    }
}
