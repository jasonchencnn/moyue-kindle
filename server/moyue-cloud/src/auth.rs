use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use axum::{
    body::Bytes,
    extract::{FromRequestParts, Query, State},
    http::{header, request::Parts, HeaderMap, StatusCode},
    Json,
};
use serde::{Deserialize, Serialize};
use sqlx::{AnyConnection, Row};
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::{
    db::now_ms,
    error::{Error, Result},
    signing::{decode, digest, encode, random},
    App,
};

const ACCESS_TTL: i64 = 3600;
const REFRESH_TTL: i64 = 30 * 24 * 3600;
const JWT_HEADER: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9";

pub(crate) struct Passwords {
    workers: std::sync::Arc<Semaphore>,
    dummy: String,
}

impl Passwords {
    pub(crate) async fn new() -> Result<Self> {
        let dummy = tokio::task::spawn_blocking(|| password_hash(&random::<32>()?))
            .await
            .map_err(Error::internal)??;
        Ok(Self {
            workers: std::sync::Arc::new(Semaphore::new(4)),
            dummy,
        })
    }

    fn worker(&self) -> Result<tokio::sync::OwnedSemaphorePermit> {
        self.workers
            .clone()
            .try_acquire_owned()
            .map_err(|_| Error(StatusCode::TOO_MANY_REQUESTS, "Try again later"))
    }
}

fn password_hash(password: &[u8]) -> Result<String> {
    let salt = SaltString::encode_b64(&random::<16>()?).map_err(Error::internal)?;
    Argon2::default()
        .hash_password(password, &salt)
        .map(|hash| hash.to_string())
        .map_err(Error::internal)
}

#[derive(Deserialize)]
struct Credentials {
    email: String,
    password: String,
}

fn email(value: &str) -> Result<String> {
    let trimmed = value.trim();
    let Some((name, domain)) = trimmed.split_once('@') else {
        return Err(Error::bad("Invalid email"));
    };
    if trimmed.len() > 254
        || name.is_empty()
        || domain.is_empty()
        || domain.contains('@')
        || trimmed
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(Error::bad("Invalid email"));
    }
    Ok(trimmed.to_lowercase())
}

#[derive(Serialize, Deserialize)]
pub(crate) struct User {
    pub(crate) id: String,
    pub(crate) email: String,
}

#[derive(Serialize)]
pub(crate) struct Session {
    pub(crate) access_token: String,
    pub(crate) refresh_token: String,
    pub(crate) expires_in: i64,
    pub(crate) token_type: &'static str,
    pub(crate) user: User,
}

#[derive(Serialize, Deserialize)]
struct Claims {
    sub: String,
    email: String,
    session_id: String,
    aud: String,
    role: String,
    iat: i64,
    exp: i64,
}

pub(crate) struct Access {
    pub(crate) user_id: String,
    session_id: String,
}

impl FromRequestParts<App> for Access {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self> {
        access(app, &parts.headers)
    }
}

fn access(app: &App, headers: &HeaderMap) -> Result<Access> {
    let denied = || Error::forbidden("Not authenticated");
    let value = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok());
    let (scheme, token) = value
        .and_then(|value| value.split_once(' '))
        .ok_or_else(denied)?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return Err(denied());
    }
    let (data, signature) = token.rsplit_once('.').ok_or_else(denied)?;
    let (jwt_header, payload) = data.split_once('.').ok_or_else(denied)?;
    if jwt_header != JWT_HEADER || !app.jwt.verify(data, signature) {
        return Err(denied());
    }
    let claims: Claims = decode(payload)
        .and_then(|json| serde_json::from_slice(&json).ok())
        .ok_or_else(denied)?;
    if claims.exp <= now_ms() / 1000
        || claims.aud != "authenticated"
        || claims.role != "authenticated"
    {
        return Err(denied());
    }
    Ok(Access {
        user_id: claims.sub,
        session_id: claims.session_id,
    })
}

pub(crate) async fn user_by_id(conn: &mut AnyConnection, id: String) -> Result<User> {
    let email = sqlx::query_scalar("SELECT email FROM users WHERE id = $1")
        .bind(&id)
        .fetch_one(conn)
        .await?;
    Ok(User { id, email })
}

pub(crate) async fn issue(
    app: &App,
    conn: &mut AnyConnection,
    user: User,
    session_id: String,
) -> Result<Session> {
    let refresh_token = crate::signing::token()?;
    sqlx::query(
        "INSERT INTO refresh_tokens (session_id, user_id, token_hash, expires_at)
         VALUES ($1, $2, $3, $4)",
    )
    .bind(&session_id)
    .bind(&user.id)
    .bind(digest(&refresh_token))
    .bind(now_ms() / 1000 + REFRESH_TTL)
    .execute(conn)
    .await?;
    session(app, user, session_id, refresh_token)
}

fn session(app: &App, user: User, session_id: String, refresh_token: String) -> Result<Session> {
    let now = now_ms() / 1000;
    let claims = Claims {
        sub: user.id.clone(),
        email: user.email.clone(),
        session_id,
        aud: "authenticated".into(),
        role: "authenticated".into(),
        iat: now,
        exp: now + ACCESS_TTL,
    };
    let payload = encode(serde_json::to_vec(&claims).map_err(Error::internal)?);
    let data = format!("{JWT_HEADER}.{payload}");
    let access_token = format!("{data}.{}", app.jwt.sign(&data));
    Ok(Session {
        access_token,
        refresh_token,
        expires_in: ACCESS_TTL,
        token_type: "bearer",
        user,
    })
}

pub(crate) async fn signup(
    State(app): State<App>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<Session>> {
    let credentials: Credentials =
        serde_json::from_value(body).map_err(|_| Error::bad("Email and password required"))?;
    let email = email(&credentials.email)?;
    if !(6..=1024).contains(&credentials.password.len()) {
        return Err(Error::bad("Password must be 6 to 1024 bytes"));
    }
    let permit = app.passwords.worker()?;
    let hash = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        password_hash(credentials.password.as_bytes())
    })
    .await
    .map_err(Error::internal)??;

    let mut conn = app.db.begin().await?;
    let id = Uuid::new_v4().to_string();
    let inserted = sqlx::query(
        "INSERT INTO users (id, email, password_hash, quota_bytes) VALUES ($1, $2, $3, $4)
         ON CONFLICT (email) DO NOTHING",
    )
    .bind(&id)
    .bind(&email)
    .bind(hash)
    .bind(app.quota)
    .execute(&mut *conn)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(Error(StatusCode::CONFLICT, "User already registered"));
    }
    let session = issue(
        &app,
        &mut conn,
        User { id, email },
        Uuid::new_v4().to_string(),
    )
    .await?;
    conn.commit().await?;
    Ok(Json(session))
}

#[derive(Deserialize)]
pub(crate) struct Grant {
    grant_type: String,
}

#[derive(Deserialize)]
pub(crate) struct Refresh {
    refresh_token: String,
}

pub(crate) async fn token(
    State(app): State<App>,
    Query(grant): Query<Grant>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<Session>> {
    match grant.grant_type.as_str() {
        "password" => {
            let credentials = serde_json::from_value(body)
                .map_err(|_| Error::bad("Email and password required"))?;
            password_login(&app, credentials).await.map(Json)
        }
        "refresh_token" => {
            let Refresh { refresh_token } =
                serde_json::from_value(body).map_err(|_| Error::bad("Refresh token required"))?;
            refresh(&app, &refresh_token).await.map(Json)
        }
        _ => Err(Error::bad("Unsupported grant_type")),
    }
}

async fn password_login(app: &App, credentials: Credentials) -> Result<Session> {
    let denied = || Error::bad("Invalid login credentials");
    let email = email(&credentials.email).map_err(|_| denied())?;
    if credentials.password.len() > 1024 {
        return Err(denied());
    }

    let existing = sqlx::query("SELECT id, password_hash FROM users WHERE email = $1")
        .bind(&email)
        .fetch_optional(&app.db)
        .await?;
    let (id, hash) = match existing {
        Some(row) => (
            Some(row.try_get::<String, _>("id")?),
            row.try_get("password_hash")?,
        ),
        None => (None, app.passwords.dummy.clone()),
    };
    let permit = app.passwords.worker()?;
    let valid = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        PasswordHash::new(&hash).is_ok_and(|hash| {
            Argon2::default()
                .verify_password(credentials.password.as_bytes(), &hash)
                .is_ok()
        })
    })
    .await
    .map_err(Error::internal)?;
    let id = id.filter(|_| valid).ok_or_else(denied)?;
    let mut conn = app.db.begin().await?;
    sqlx::query("DELETE FROM refresh_tokens WHERE user_id = $1 AND expires_at <= $2")
        .bind(&id)
        .bind(now_ms() / 1000)
        .execute(&mut *conn)
        .await?;
    let session = issue(
        app,
        &mut conn,
        User { id, email },
        Uuid::new_v4().to_string(),
    )
    .await?;
    conn.commit().await?;
    Ok(session)
}

async fn refresh(app: &App, token: &str) -> Result<Session> {
    let mut conn = app.db.begin().await?;
    let now = now_ms() / 1000;
    let next = crate::signing::token()?;
    let row = sqlx::query(
        "UPDATE refresh_tokens SET token_hash = $1, expires_at = $2
         WHERE token_hash = $3 AND expires_at > $4
         RETURNING user_id, session_id",
    )
    .bind(digest(&next))
    .bind(now + REFRESH_TTL)
    .bind(digest(token))
    .bind(now)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| Error::bad("Invalid refresh token"))?;
    let user = user_by_id(&mut conn, row.try_get("user_id")?).await?;
    let session = session(app, user, row.try_get("session_id")?, next)?;
    conn.commit().await?;
    Ok(session)
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "lowercase")]
enum LogoutScope {
    #[default]
    Local,
    Global,
    Others,
}

#[derive(Deserialize)]
pub(crate) struct LogoutQuery {
    #[serde(default)]
    scope: LogoutScope,
}

pub(crate) async fn logout(
    State(app): State<App>,
    Query(query): Query<LogoutQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode> {
    let refresh = if body.is_empty() {
        None
    } else {
        Some(
            serde_json::from_slice::<Refresh>(&body)
                .map_err(|_| Error::bad("Invalid logout payload"))?,
        )
    };

    if headers.contains_key(header::AUTHORIZATION) {
        let claims = access(&app, &headers)?;
        if let Some(body) = refresh {
            sqlx::query("DELETE FROM refresh_tokens WHERE user_id = $1 AND token_hash = $2")
                .bind(&claims.user_id)
                .bind(digest(&body.refresh_token))
                .execute(&app.db)
                .await?;
        } else if matches!(query.scope, LogoutScope::Global) {
            sqlx::query("DELETE FROM refresh_tokens WHERE user_id = $1")
                .bind(&claims.user_id)
                .execute(&app.db)
                .await?;
        } else {
            let revoke = if matches!(query.scope, LogoutScope::Local) {
                "session_id = $2"
            } else {
                "session_id <> $2"
            };
            sqlx::query(&format!(
                "DELETE FROM refresh_tokens WHERE user_id = $1 AND {revoke}"
            ))
            .bind(&claims.user_id)
            .bind(&claims.session_id)
            .execute(&app.db)
            .await?;
        }
    } else if let Some(body) = refresh {
        sqlx::query("DELETE FROM refresh_tokens WHERE token_hash = $1")
            .bind(digest(&body.refresh_token))
            .execute(&app.db)
            .await?;
    } else {
        return Err(Error::forbidden("Not authenticated"));
    }
    Ok(StatusCode::NO_CONTENT)
}
