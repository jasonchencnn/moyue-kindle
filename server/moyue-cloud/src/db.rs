use chrono::{DateTime, SecondsFormat, Utc};
use sqlx::{any::AnyPoolOptions, migrate::Migrator, AnyConnection, AnyPool};

static SQLITE: Migrator = sqlx::migrate!("./migrations/sqlite");
static POSTGRES: Migrator = sqlx::migrate!("./migrations/pg");

pub(crate) async fn connect(
    url: &str,
) -> Result<AnyPool, Box<dyn std::error::Error + Send + Sync>> {
    sqlx::any::install_default_drivers();
    let sqlite = url.starts_with("sqlite:");
    // A single SQLite connection also keeps an in-memory database shared by every request.
    let pool = AnyPoolOptions::new()
        .max_connections(if sqlite { 1 } else { 10 })
        .connect(url)
        .await?;
    if sqlite {
        SQLITE.run(&pool).await?;
    } else {
        POSTGRES.run(&pool).await?;
    }
    Ok(pool)
}

pub(crate) fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub(crate) fn iso(ms: i64) -> Option<String> {
    DateTime::from_timestamp_millis(ms)
        .map(|date| date.to_rfc3339_opts(SecondsFormat::Millis, true))
}

pub(crate) fn iso_now(ms: i64) -> String {
    iso(ms).expect("server clock within ISO-8601 range")
}

// The user row serializes read/merge/write operations for this account.
// A persisted clock keeps distinct commits visible even when they land in the same ms.
pub(crate) async fn write_clock(conn: &mut AnyConnection, user: &str) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "UPDATE users SET sync_clock = CASE WHEN sync_clock >= $1 THEN sync_clock + 1 ELSE $1 END
         WHERE id = $2 RETURNING sync_clock",
    )
    .bind(now_ms())
    .bind(user)
    .fetch_one(conn)
    .await
}

pub(crate) async fn lock_user(conn: &mut AnyConnection, user: &str) -> sqlx::Result<()> {
    sqlx::query("UPDATE users SET sync_clock = sync_clock WHERE id = $1")
        .bind(user)
        .execute(conn)
        .await?;
    Ok(())
}
