use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    auth::{self, Access},
    db::now_ms,
    error::{Error, Result},
    signing::{digest, random, token},
    App,
};

const TTL: i64 = 600;
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

fn pair_code() -> Result<String> {
    let bytes = random::<8>()?;
    let mut code = String::with_capacity(9);
    for (index, byte) in bytes.into_iter().enumerate() {
        if index == 4 {
            code.push('-');
        }
        code.push(char::from(ALPHABET[usize::from(byte & 31)]));
    }
    Ok(code)
}

pub(crate) async fn start(State(app): State<App>) -> Result<Json<Value>> {
    let now = now_ms() / 1000;
    sqlx::query("DELETE FROM device_pairs WHERE expires_at <= $1")
        .bind(now)
        .execute(&app.db)
        .await?;
    let poll_token = token()?;
    let poll_hash = digest(&poll_token);
    for _ in 0..4 {
        let code = pair_code()?;
        let inserted = sqlx::query(
            "INSERT INTO device_pairs (pair_code, poll_hash, expires_at) VALUES ($1, $2, $3)
             ON CONFLICT (pair_code) DO NOTHING",
        )
        .bind(&code)
        .bind(&poll_hash)
        .bind(now + TTL)
        .execute(&app.db)
        .await?;
        if inserted.rows_affected() == 1 {
            return Ok(Json(
                json!({ "pair_code": code, "poll_token": poll_token, "expires_in": TTL }),
            ));
        }
    }
    Err(Error::internal("could not allocate pairing code"))
}

#[derive(Deserialize)]
pub(crate) struct Confirm {
    pair_code: String,
}

pub(crate) async fn confirm(
    State(app): State<App>,
    access: Access,
    Json(body): Json<Confirm>,
) -> Result<Json<Value>> {
    let normalized = body.pair_code.trim().to_ascii_uppercase();
    let changed = sqlx::query(
        "UPDATE device_pairs SET user_id = $1
         WHERE pair_code = $2 AND expires_at > $3 AND user_id IS NULL",
    )
    .bind(&access.user_id)
    .bind(normalized)
    .bind(now_ms() / 1000)
    .execute(&app.db)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(gone());
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct Poll {
    poll_token: String,
}

pub(crate) async fn poll(State(app): State<App>, Json(body): Json<Poll>) -> Result<Response> {
    let hash = digest(&body.poll_token);
    let now = now_ms() / 1000;
    let mut conn = app.db.begin().await?;
    let user: Option<String> = sqlx::query_scalar(
        "DELETE FROM device_pairs WHERE poll_hash = $1 AND expires_at > $2 AND user_id IS NOT NULL
         RETURNING user_id",
    )
    .bind(&hash)
    .bind(now)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(id) = user {
        let user = auth::user_by_id(&mut conn, id).await?;
        let session = auth::issue(&app, &mut conn, user, Uuid::new_v4().to_string()).await?;
        conn.commit().await?;
        return Ok(Json(json!({
            "access_token": session.access_token,
            "refresh_token": session.refresh_token,
            "user": session.user
        }))
        .into_response());
    }

    let pending = sqlx::query_scalar::<_, i64>(
        "SELECT expires_at FROM device_pairs WHERE poll_hash = $1 AND expires_at > $2",
    )
    .bind(hash)
    .bind(now)
    .fetch_optional(&mut *conn)
    .await?;
    conn.commit().await?;
    if pending.is_some() {
        Ok((StatusCode::ACCEPTED, Json(json!({ "status": "pending" }))).into_response())
    } else {
        Err(gone())
    }
}

fn gone() -> Error {
    Error(StatusCode::GONE, "Pairing expired or already used")
}
