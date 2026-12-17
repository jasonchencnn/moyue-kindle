//! Password authentication, persistent sessions, and device pairing.

use inkread_core::sync::{
    build_password_login_request, build_refresh_request, HttpRequest, Session,
};
use serde::{Deserialize, Serialize};

use crate::db::identity::{self, StoredSession};
use crate::http::{bearer, check_status, json_post, json_response};
use crate::{lock, now_ms, Sdk, SdkError, SdkResult};

/// Account details safe to expose to host UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthSession {
    /// Account ID assigned by the authentication service.
    pub user_id: String,
    /// Account email, when provided by the service.
    pub email: Option<String>,
    /// Access token expiration in Unix milliseconds.
    pub expires_at_ms: i64,
}

/// A signup may require email confirmation before establishing a session.
#[derive(Debug, PartialEq, Eq)]
pub enum RegisterResult {
    /// The server established and returned a session.
    SignedIn {
        /// Account ID.
        user_id: String,
        /// Account email, when available.
        email: Option<String>,
        /// Access token expiration in Unix milliseconds.
        expires_at_ms: i64,
    },
    /// The user needs to confirm their email address.
    ConfirmationRequired,
}

/// A newly issued device pairing challenge.
#[derive(Deserialize)]
pub struct PairChallenge {
    /// Human-readable short code.
    pub pair_code: String,
    /// Secret token the initiating device uses to poll.
    pub poll_token: String,
    /// Seconds until the code expires.
    pub expires_in: u32,
}

/// State of a device pairing attempt.
#[derive(Debug, PartialEq, Eq)]
pub enum PairPollResult {
    /// The other device has yet to confirm.
    Pending,
    /// The server has established a session on this device.
    SignedIn {
        /// Account ID.
        user_id: String,
        /// Account email, when available.
        email: Option<String>,
        /// Access token expiration in Unix milliseconds.
        expires_at_ms: i64,
    },
    /// The pairing attempt has expired.
    Expired,
}

#[derive(Serialize)]
struct Credentials<'a> {
    email: &'a str,
    password: &'a str,
}

#[derive(Deserialize)]
struct User {
    id: String,
    email: Option<String>,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: String,
    expires_in: Option<u32>,
    user: User,
}

#[derive(Serialize)]
struct PairStart<'a> {
    device_name: &'a str,
    device_model: &'a str,
}

#[derive(Serialize)]
struct PairConfirm<'a> {
    pair_code: &'a str,
}

#[derive(Serialize)]
struct PairPoll<'a> {
    poll_token: &'a str,
}

#[derive(Deserialize)]
struct PairConfirmation {
    ok: bool,
}

impl StoredSession {
    fn view(&self) -> AuthSession {
        AuthSession {
            user_id: self.user_id.clone(),
            email: self.email.clone(),
            expires_at_ms: self.token.expires_at,
        }
    }
}

fn save_tokens(sdk: &Sdk, tokens: Tokens) -> SdkResult<StoredSession> {
    if tokens.access_token.is_empty()
        || tokens.refresh_token.is_empty()
        || tokens.user.id.is_empty()
    {
        return Err(SdkError::Data(
            "authentication response is missing account or token data".into(),
        ));
    }
    let session = StoredSession {
        token: Session::new(
            tokens.access_token,
            tokens.refresh_token,
            now_ms() + i64::from(tokens.expires_in.unwrap_or(3600)) * 1000,
        ),
        user_id: tokens.user.id,
        email: tokens.user.email,
    };
    let connection = lock(&sdk.db)?;
    identity::save(&connection, &sdk.config, &session)?;
    Ok(session)
}

fn auth_header(sdk: &Sdk, request: HttpRequest) -> HttpRequest {
    if sdk.config.supabase_anon_key.is_empty() {
        request
    } else {
        request.with_header("apikey", &sdk.config.supabase_anon_key)
    }
}

fn token_request(sdk: &Sdk, mut request: HttpRequest) -> SdkResult<StoredSession> {
    if sdk.config.supabase_anon_key.is_empty() {
        request.headers.retain(|(header, _)| header != "apikey");
    }
    let response = sdk.http.send(request)?;
    let tokens = json_response(response)?;
    save_tokens(sdk, tokens)
}

/// Register an email/password account through GoTrue.
pub fn auth_register(sdk: &Sdk, email: String, password: String) -> SdkResult<RegisterResult> {
    let _cloud = lock(&sdk.cloud)?;
    let request = json_post(
        format!("{}/auth/v1/signup", sdk.config.supabase_url),
        &Credentials {
            email: &email,
            password: &password,
        },
    )?;
    let response: serde_json::Value = json_response(sdk.http.send(auth_header(sdk, request))?)?;
    if response
        .get("access_token")
        .is_some_and(|value| !value.is_null())
    {
        let tokens = serde_json::from_value(response)
            .map_err(|_| SdkError::Data("invalid signup token response".into()))?;
        let session = save_tokens(sdk, tokens)?;
        Ok(RegisterResult::SignedIn {
            user_id: session.user_id,
            email: session.email,
            expires_at_ms: session.token.expires_at,
        })
    } else if response
        .get("user")
        .unwrap_or(&response)
        .get("id")
        .and_then(|id| id.as_str())
        .is_some_and(|id| !id.is_empty())
    {
        Ok(RegisterResult::ConfirmationRequired)
    } else {
        Err(SdkError::Data(
            "signup response is missing account information".into(),
        ))
    }
}

/// Sign in and persist a password-grant session.
pub fn auth_login(sdk: &Sdk, email: String, password: String) -> SdkResult<AuthSession> {
    let _cloud = lock(&sdk.cloud)?;
    let request = build_password_login_request(&sdk.config, &email, &password)
        .map_err(|_| SdkError::Data("invalid password grant".into()))?;
    Ok(token_request(sdk, request)?.view())
}

/// Rotate the stored refresh token and return the new session details.
pub fn auth_refresh(sdk: &Sdk) -> SdkResult<AuthSession> {
    let _cloud = lock(&sdk.cloud)?;
    Ok(refresh(sdk, &session(sdk)?)?.view())
}

fn session(sdk: &Sdk) -> SdkResult<StoredSession> {
    let connection = lock(&sdk.db)?;
    identity::load(&connection, &sdk.config)?.ok_or(SdkError::NotAuthenticated)
}

fn refresh(sdk: &Sdk, current: &StoredSession) -> SdkResult<StoredSession> {
    let request = build_refresh_request(&sdk.config, &current.token.refresh_token)
        .map_err(|_| SdkError::Data("invalid refresh grant".into()))?;
    match token_request(sdk, request) {
        Err(SdkError::HttpStatus(400 | 401 | 403)) => {
            let connection = lock(&sdk.db)?;
            identity::clear(&connection)?;
            Err(SdkError::NotAuthenticated)
        }
        result => result,
    }
}

pub(crate) fn active_session(sdk: &Sdk) -> SdkResult<StoredSession> {
    let current = session(sdk)?;
    if current.token.is_expired(now_ms(), 30_000) {
        refresh(sdk, &current)
    } else {
        Ok(current)
    }
}

/// Clear the local session and ask GoTrue to revoke this device's session.
pub fn auth_logout(sdk: &Sdk) -> SdkResult<()> {
    let _cloud = lock(&sdk.cloud)?;
    let current = {
        let connection = lock(&sdk.db)?;
        let current = identity::load(&connection, &sdk.config)?;
        identity::clear(&connection)?;
        current
    };
    if let Some(current) = current {
        let request = HttpRequest::new(
            "POST",
            format!("{}/auth/v1/logout?scope=local", sdk.config.supabase_url),
        );
        let response = sdk.http.send(auth_header(
            sdk,
            bearer(request, &current.token.access_token),
        ))?;
        if !matches!(response.status, 401 | 403) {
            check_status(response.status)?;
        }
    }
    Ok(())
}

/// Read the persisted session details without making a network request.
pub fn auth_current_session(sdk: &Sdk) -> SdkResult<Option<AuthSession>> {
    let connection = lock(&sdk.db)?;
    Ok(identity::load(&connection, &sdk.config)?.map(|session| session.view()))
}

/// Request a new device code and its polling token.
pub fn pair_start(
    sdk: &Sdk,
    device_name: String,
    device_model: String,
) -> SdkResult<PairChallenge> {
    let request = json_post(
        format!("{}/device/pair/start", sdk.config.api_base),
        &PairStart {
            device_name: &device_name,
            device_model: &device_model,
        },
    )?;
    json_response(sdk.http.send(request)?)
}

/// Confirm a pairing code using the currently signed-in account.
pub fn pair_confirm(sdk: &Sdk, pair_code: String) -> SdkResult<()> {
    let _cloud = lock(&sdk.cloud)?;
    let session = active_session(sdk)?;
    let code: String = pair_code
        .chars()
        .filter(|c| *c != '-' && !c.is_whitespace())
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        })
        .collect();
    if code.len() != 8
        || !code
            .bytes()
            .all(|c| b"0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(&c))
    {
        return Err(SdkError::Data(
            "expected an 8-character pairing code".into(),
        ));
    }
    let (first, second) = code.split_at(4);
    let pair_code = format!("{first}-{second}");
    let request = json_post(
        format!("{}/device/pair/confirm", sdk.config.api_base),
        &PairConfirm {
            pair_code: &pair_code,
        },
    )?;
    let response: PairConfirmation = json_response(
        sdk.http
            .send(bearer(request, &session.token.access_token))?,
    )?;
    if !response.ok {
        return Err(SdkError::Data("pairing confirmation was declined".into()));
    }
    Ok(())
}

/// Poll a device code and persist any issued session.
pub fn pair_poll(sdk: &Sdk, poll_token: String) -> SdkResult<PairPollResult> {
    let _cloud = lock(&sdk.cloud)?;
    let request = json_post(
        format!("{}/device/pair/poll", sdk.config.api_base),
        &PairPoll {
            poll_token: &poll_token,
        },
    )?;
    let response = sdk.http.send(request)?;
    match response.status {
        202 => Ok(PairPollResult::Pending),
        410 => Ok(PairPollResult::Expired),
        _ => {
            let tokens = json_response(response)?;
            let session = save_tokens(sdk, tokens)?;
            Ok(PairPollResult::SignedIn {
                user_id: session.user_id,
                email: session.email,
                expires_at_ms: session.token.expires_at,
            })
        }
    }
}
