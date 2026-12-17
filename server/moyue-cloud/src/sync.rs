use std::collections::BTreeMap;

use axum::{
    extract::{rejection::JsonRejection, Query, State},
    http::header,
    response::IntoResponse,
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sqlx::{any::AnyArguments, query::Query as SqlQuery, Any, AnyConnection, Row};

use crate::{
    auth::Access,
    db::{iso, iso_now, write_clock},
    error::{Error, Result},
    App,
};

type Record = Map<String, Value>;

const DUMMY_HASH: &str = "00000000000000000000000000000000";
const WRITE_BATCH_SIZE: usize = 100;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Table {
    Books,
    Configs,
    Notes,
    StatBooks,
    StatPages,
}

impl Table {
    fn name(self) -> &'static str {
        match self {
            Self::Books => "books",
            Self::Configs => "book_configs",
            Self::Notes => "book_notes",
            Self::StatBooks => "stat_books",
            Self::StatPages => "stat_pages",
        }
    }

    fn keys(self) -> &'static [&'static str] {
        match self {
            Self::Notes => &["id"],
            Self::StatPages => &["page", "start_time"],
            _ => &[],
        }
    }

    fn cursor(self, row: &Record) -> i64 {
        match self {
            Self::Books => stamp(row, "synced_at"),
            Self::Configs | Self::Notes => change(row).0,
            Self::StatBooks | Self::StatPages => stamp(row, "updated_at"),
        }
    }
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Books,
    Configs,
    Notes,
    Stats,
}

#[derive(Deserialize)]
pub(crate) struct Pull {
    since: String,
    #[serde(rename = "type")]
    kind: Option<Kind>,
    book: Option<String>,
    meta_hash: Option<String>,
    limit: Option<i64>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Data {
    books: Vec<Record>,
    configs: Vec<Record>,
    notes: Vec<Record>,
    stat_books: Vec<Record>,
    stat_pages: Vec<Record>,
}

impl Data {
    fn records(&mut self, table: Table) -> &mut Vec<Record> {
        match table {
            Table::Books => &mut self.books,
            Table::Configs => &mut self.configs,
            Table::Notes => &mut self.notes,
            Table::StatBooks => &mut self.stat_books,
            Table::StatPages => &mut self.stat_pages,
        }
    }
}

const TABLES: [(Table, Kind); 5] = [
    (Table::Books, Kind::Books),
    (Table::Configs, Kind::Configs),
    (Table::Notes, Kind::Notes),
    (Table::StatBooks, Kind::Stats),
    (Table::StatPages, Kind::Stats),
];

pub(crate) async fn pull(
    State(app): State<App>,
    access: Access,
    Query(params): Query<Pull>,
) -> Result<impl IntoResponse> {
    if !params.since.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Error::bad("Invalid since"));
    }
    let since = params
        .since
        .parse::<i64>()
        .map_err(|_| Error::bad("Invalid since"))?;
    if iso(since).is_none() {
        return Err(Error::bad("Invalid since"));
    }
    if params.limit.is_some_and(|limit| limit <= 0) {
        return Err(Error::bad("Invalid limit"));
    }
    let mut data = Data::default();
    for (table, kind) in TABLES {
        if params
            .kind
            .as_ref()
            .is_some_and(|selected| *selected != kind)
        {
            continue;
        }
        *data.records(table) = pull_rows(&app, &access.user_id, &params, table, since).await?;
    }
    if data.books.is_empty() && since < 1000 && matches!(params.kind, None | Some(Kind::Books)) {
        let mut conn = app.db.begin().await?;
        // A client may advance its cursor from the dummy row. Reserve that
        // millisecond so a real book committed right after it remains visible.
        let clock = write_clock(&mut conn, &access.user_id).await?;
        let book_exists = sqlx::query_scalar::<_, i64>(
            "SELECT CAST(1 AS BIGINT) FROM books WHERE user_id = $1 LIMIT 1",
        )
        .bind(&access.user_id)
        .fetch_optional(&mut *conn)
        .await?
        .is_some();
        conn.commit().await?;
        if book_exists {
            data.books = pull_rows(&app, &access.user_id, &params, Table::Books, since).await?;
        } else {
            let time = iso_now(clock);
            data.books.push(as_record(json!({
                "user_id": access.user_id, "book_hash": DUMMY_HASH,
                "title": "Dummy Book", "format": "EPUB", "author": "",
                "created_at": time, "updated_at": time, "deleted_at": time, "synced_at": time
            })));
        }
    }
    data.notes = dedupe_notes(data.notes);
    for row in data.stat_books.iter_mut().chain(&mut data.stat_pages) {
        row.insert("updated_at_ms".into(), json!(stamp(row, "updated_at")));
    }
    Ok((
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::PRAGMA, "no-cache"),
        ],
        Json(data),
    ))
}

async fn pull_rows(
    app: &App,
    user: &str,
    params: &Pull,
    table: Table,
    since: i64,
) -> Result<Vec<Record>> {
    let name = table.name();
    // Readest returns all stat_books and only filters stat_pages by book_hash.
    let (book, meta) = match table {
        Table::StatBooks => (None, None),
        Table::StatPages => (params.book.as_deref(), None),
        _ => (params.book.as_deref(), params.meta_hash.as_deref()),
    };
    let keys = table.keys().join(", ");
    let mut order = "book_hash".to_owned();
    if !keys.is_empty() {
        order.push_str(", ");
        order.push_str(&keys);
    }
    let filter = "user_id = $1 AND cursor_ms > $2
        AND ((CAST($3 AS TEXT) IS NULL AND CAST($4 AS TEXT) IS NULL)
             OR book_hash = $3 OR meta_hash = $4)";
    let base = format!("SELECT record, cursor_ms FROM {name} WHERE {filter}");
    let limit = match (&params.kind, table) {
        (Some(Kind::Books), Table::Books) | (_, Table::StatPages) => params.limit,
        _ => None,
    };
    let rows = if let Some(limit) = limit {
        // A single statement completes the trailing millisecond using the same
        // snapshot and filters as the initial page, even during concurrent writes.
        let sql = format!(
            "{base} AND cursor_ms <= COALESCE((
                SELECT cursor_ms FROM {name} WHERE {filter}
                ORDER BY cursor_ms LIMIT 1 OFFSET $5
            ), cursor_ms) ORDER BY cursor_ms, {order}"
        );
        sqlx::query(&sql)
            .bind(user)
            .bind(since)
            .bind(book)
            .bind(meta)
            .bind(limit - 1)
            .fetch_all(&app.db)
            .await?
    } else {
        let sql = format!("{base} ORDER BY cursor_ms, {order}");
        sqlx::query(&sql)
            .bind(user)
            .bind(since)
            .bind(book)
            .bind(meta)
            .fetch_all(&app.db)
            .await?
    };
    rows.iter()
        .map(|row| parse_record(row.try_get("record")?))
        .collect()
}

pub(crate) async fn push(
    State(app): State<App>,
    access: Access,
    body: std::result::Result<Json<Data>, JsonRejection>,
) -> Result<impl IntoResponse> {
    let Json(mut data) = body.map_err(|_| Error::bad("Invalid sync payload"))?;
    let user = &access.user_id;
    // Validate the batch before taking the user lock.
    for (table, _) in TABLES {
        for row in data.records(table) {
            normalize(table, row, user)?;
        }
    }
    let mut conn = app.db.begin().await?;
    let clock = write_clock(&mut conn, user).await?;
    for (table, _) in TABLES {
        let records = data.records(table);
        for batch in records.chunks_mut(WRITE_BATCH_SIZE) {
            for input in batch {
                let row = std::mem::take(input);
                *input = merge_one(&mut conn, table, user, row, clock).await?;
            }
        }
    }
    // A config can update a book also sent in this push. Return the final row,
    // including any piggyback update, in the authoritative books response.
    for book in &mut data.books {
        *book = read_row(&mut conn, Table::Books, user, book)
            .await?
            .ok_or_else(|| Error::internal("authoritative book is missing"))?;
    }
    for (table, records) in [
        (Table::Configs, &mut data.configs),
        (Table::Notes, &mut data.notes),
    ] {
        for row in records {
            *row = read_row(&mut conn, table, user, row)
                .await?
                .ok_or_else(|| Error::internal("authoritative sync record is missing"))?;
        }
    }
    conn.commit().await?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({
            "books": data.books, "configs": data.configs, "notes": data.notes
        })),
    ))
}

async fn merge_one(
    conn: &mut AnyConnection,
    table: Table,
    user: &str,
    mut client: Record,
    clock: i64,
) -> Result<Record> {
    let server = read_row(conn, table, user, &client).await?;
    let mut merged = if let Some(server) = &server {
        match table {
            Table::Books => merge_book(&client, server),
            Table::Configs => {
                if row_wins(&client, server) {
                    client
                } else {
                    server.clone()
                }
            }
            Table::Notes => {
                if note_wins(&client, server) {
                    client
                } else {
                    server.clone()
                }
            }
            Table::StatPages if client["duration"].as_i64() <= server["duration"].as_i64() => {
                return Ok(server.clone());
            }
            Table::StatBooks | Table::StatPages => {
                client.insert("updated_at".into(), json!(iso_now(clock)));
                client
            }
        }
    } else {
        if table == Table::Books {
            let upload: Option<i64> = sqlx::query_scalar(
                "SELECT MAX(updated_at) FROM files WHERE user_id = $1 AND book_hash = $2 AND is_book = 1",
            )
            .bind(user)
            .bind(client["book_hash"].as_str())
            .fetch_one(&mut *conn)
            .await?;
            if let Some(upload) = upload {
                client.insert("uploaded_at".into(), json!(iso_now(upload)));
            }
        }
        client.insert("updated_at".into(), json!(iso_now(clock)));
        client
    };

    if Some(&merged) != server.as_ref() {
        if table == Table::Books {
            merged.insert("synced_at".into(), json!(iso_now(clock)));
        }
        save_row(conn, table, user, &merged).await?;
    }
    if table == Table::Configs {
        piggyback(conn, user, &merged, clock).await?;
    }
    Ok(merged)
}

async fn piggyback(
    conn: &mut AnyConnection,
    user: &str,
    config: &Record,
    clock: i64,
) -> Result<()> {
    let Some(progress) =
        text(config, "progress").and_then(|value| serde_json::from_str::<[u32; 2]>(value).ok())
    else {
        return Ok(());
    };
    if let Some(mut book) = read_row(conn, Table::Books, user, config).await? {
        if stamp(&book, "updated_at") < stamp(config, "updated_at") {
            book.insert("updated_at".into(), config["updated_at"].clone());
            book.insert("synced_at".into(), json!(iso_now(clock)));
            book.insert("progress".into(), json!(progress));
            save_row(conn, Table::Books, user, &book).await?;
        }
    }
    Ok(())
}

pub(crate) async fn mark_uploaded(
    conn: &mut AnyConnection,
    user: &str,
    book_hash: &str,
    clock: i64,
) -> Result<()> {
    let key = as_record(json!({ "book_hash": book_hash }));
    if let Some(mut book) = read_row(conn, Table::Books, user, &key).await? {
        book.insert("uploaded_at".into(), json!(iso_now(clock)));
        book.insert("synced_at".into(), json!(iso_now(clock)));
        save_row(conn, Table::Books, user, &book).await?;
    }
    Ok(())
}

async fn read_row(
    conn: &mut AnyConnection,
    table: Table,
    user: &str,
    key: &Record,
) -> Result<Option<Record>> {
    let mut sql = format!(
        "SELECT record FROM {} WHERE user_id = $1 AND book_hash = $2",
        table.name()
    );
    for (index, column) in table.keys().iter().enumerate() {
        sql.push_str(&format!(" AND {column} = ${}", index + 3));
    }
    let query = sqlx::query(&sql).bind(user).bind(key["book_hash"].as_str());
    bind_keys(query, table, key)
        .fetch_optional(conn)
        .await?
        .map(|row| parse_record(row.try_get("record")?))
        .transpose()
}

async fn save_row(
    conn: &mut AnyConnection,
    table: Table,
    user: &str,
    record: &Record,
) -> Result<()> {
    let mut columns = "user_id, book_hash".to_owned();
    let mut values = "$1, $2, $3, $4, $5".to_owned();
    for (index, key) in table.keys().iter().enumerate() {
        columns.push_str(", ");
        columns.push_str(key);
        values.push_str(&format!(", ${}", index + 6));
    }
    let sql = format!(
        "INSERT INTO {} (meta_hash, cursor_ms, record, {columns}) VALUES ({values})
         ON CONFLICT ({columns}) DO UPDATE SET
           meta_hash = excluded.meta_hash, cursor_ms = excluded.cursor_ms, record = excluded.record",
        table.name()
    );
    let query = sqlx::query(&sql)
        .bind(text(record, "meta_hash"))
        .bind(table.cursor(record))
        .bind(serde_json::to_string(record).map_err(Error::internal)?)
        .bind(user)
        .bind(record["book_hash"].as_str());
    bind_keys(query, table, record).execute(conn).await?;
    Ok(())
}

fn bind_keys<'a>(
    query: SqlQuery<'a, Any, AnyArguments<'a>>,
    table: Table,
    key: &'a Record,
) -> SqlQuery<'a, Any, AnyArguments<'a>> {
    match table {
        Table::Notes => query.bind(key["id"].as_str()),
        Table::StatPages => query
            .bind(key["page"].as_i64())
            .bind(key["start_time"].as_i64()),
        _ => query,
    }
}

fn normalize(table: Table, row: &mut Record, user: &str) -> Result<()> {
    const ALIASES: &[(&str, &str)] = &[
        ("hash", "book_hash"),
        ("bookHash", "book_hash"),
        ("metaHash", "meta_hash"),
        ("sourceTitle", "source_title"),
        ("groupId", "group_id"),
        ("groupName", "group_name"),
        ("groupUpdatedAt", "group_updated_at"),
        ("readingStatus", "reading_status"),
        ("readingStatusUpdatedAt", "reading_status_updated_at"),
        ("coverHash", "cover_hash"),
        ("coverUpdatedAt", "cover_updated_at"),
        ("metadataUpdatedAt", "metadata_updated_at"),
        ("createdAt", "created_at"),
        ("updatedAt", "updated_at"),
        ("deletedAt", "deleted_at"),
        ("uploadedAt", "uploaded_at"),
        ("rsvpPosition", "rsvp_position"),
        ("searchConfig", "search_config"),
        ("viewSettings", "view_settings"),
    ];
    for &(alias, name) in ALIASES {
        if let Some(value) = row.remove(alias) {
            row.entry(name).or_insert(value);
        }
    }
    row.remove("uploaded_at");
    for name in [
        "created_at",
        "updated_at",
        "deleted_at",
        "group_updated_at",
        "reading_status_updated_at",
        "cover_updated_at",
        "metadata_updated_at",
        "last_read_time",
    ] {
        if let Some(value) = row.get_mut(name).filter(|value| !value.is_null()) {
            *value = json!(parse_stamp(value)
                .and_then(iso)
                .ok_or_else(|| Error::bad("Invalid record timestamp"))?);
        }
    }
    row.remove("userId");
    row.remove("syncedAt");
    row.remove("synced_at");
    row.remove("updated_at_ms");
    row.insert("user_id".into(), json!(user));

    if !text(row, "book_hash").is_some_and(valid_identifier) {
        return Err(Error::bad("Invalid book_hash"));
    }
    if let Some(meta) = row.get("meta_hash").filter(|value| !value.is_null()) {
        if !meta
            .as_str()
            .is_some_and(|value| value.len() <= 255 && !value.contains('\0'))
        {
            return Err(Error::bad("Invalid meta_hash"));
        }
    }

    match table {
        Table::Books => {
            for required in ["format", "title", "author"] {
                if !row.entry(required).or_insert(json!("")).is_string() {
                    return Err(Error::bad("Invalid book field type"));
                }
            }
            optional_strings(
                row,
                &[
                    "source_title",
                    "group_id",
                    "group_name",
                    "reading_status",
                    "cover_hash",
                ],
            )?;
            if present(row, "tags").is_some_and(|tags| {
                !tags
                    .as_array()
                    .is_some_and(|tags| tags.iter().all(Value::is_string))
            }) || present(row, "progress").is_some_and(|progress| {
                serde_json::from_value::<[u32; 2]>(progress.clone()).is_err()
            }) {
                return Err(Error::bad("Invalid book tags or progress"));
            }
            stringify(row, "metadata")?;
        }
        Table::Configs => {
            optional_strings(row, &["location", "xpointer"])?;
            for key in [
                "progress",
                "rsvp_position",
                "search_config",
                "view_settings",
            ] {
                stringify(row, key)?;
            }
        }
        Table::Notes => {
            if !text(row, "id").is_some_and(valid_identifier) {
                return Err(Error::bad("Invalid note id"));
            }
            if !row.entry("type").or_insert(json!("annotation")).is_string() {
                return Err(Error::bad("Invalid note type"));
            }
            row.entry("note").or_insert(json!(""));
            optional_strings(
                row,
                &[
                    "note",
                    "cfi",
                    "xpointer0",
                    "xpointer1",
                    "text",
                    "style",
                    "color",
                ],
            )?;
            if present(row, "page").is_some_and(|page| {
                !page
                    .as_u64()
                    .is_some_and(|page| u32::try_from(page).is_ok())
            }) || present(row, "global").is_some_and(|global| !global.is_boolean())
            {
                return Err(Error::bad("Invalid note page or global flag"));
            }
        }
        Table::StatPages => {
            for field in ["page", "duration", "total_pages"] {
                if !row
                    .get(field)
                    .and_then(Value::as_u64)
                    .is_some_and(|number| u32::try_from(number).is_ok())
                {
                    return Err(Error::bad("Invalid stat page"));
                }
            }
            if row.get("start_time").and_then(Value::as_i64).is_none() {
                return Err(Error::bad("Invalid start_time"));
            }
        }
        Table::StatBooks => {
            if row.get("read_count").is_some_and(|value| {
                !value
                    .as_u64()
                    .is_some_and(|count| u32::try_from(count).is_ok())
            }) || row
                .get("total_reading_time")
                .is_some_and(|value| !value.is_u64())
            {
                return Err(Error::bad("Invalid reading statistics"));
            }
        }
    }
    Ok(())
}

fn present<'a>(row: &'a Record, key: &str) -> Option<&'a Value> {
    row.get(key).filter(|value| !value.is_null())
}

fn optional_strings(row: &Record, keys: &[&str]) -> Result<()> {
    if keys
        .iter()
        .any(|key| present(row, key).is_some_and(|value| !value.is_string()))
    {
        return Err(Error::bad("Invalid sync field type"));
    }
    Ok(())
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 255 && !value.contains('\0')
}

fn stringify(row: &mut Record, key: &str) -> Result<()> {
    if let Some(value) = row
        .get_mut(key)
        .filter(|value| !value.is_null() && !value.is_string())
    {
        *value = json!(serde_json::to_string(value).map_err(Error::internal)?);
    }
    Ok(())
}

fn parse_stamp(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| {
        chrono::DateTime::parse_from_rfc3339(value.as_str()?)
            .ok()
            .map(|time| time.timestamp_millis())
    })
}

fn stamp(row: &Record, key: &str) -> i64 {
    row.get(key).and_then(parse_stamp).unwrap_or(0)
}

fn text<'a>(row: &'a Record, key: &str) -> Option<&'a str> {
    row.get(key).and_then(Value::as_str)
}

fn change(row: &Record) -> (i64, bool) {
    (
        stamp(row, "updated_at").max(stamp(row, "deleted_at")),
        row.get("deleted_at").is_some_and(|value| !value.is_null()),
    )
}

fn row_wins(client: &Record, server: &Record) -> bool {
    stamp(client, "updated_at") > stamp(server, "updated_at")
        || stamp(client, "deleted_at") > stamp(server, "deleted_at")
}

fn note_wins(client: &Record, server: &Record) -> bool {
    let (client_time, client_deleted) = change(client);
    let (server_time, server_deleted) = change(server);
    if client_time == server_time && client_deleted != server_deleted {
        client_deleted
    } else {
        row_wins(client, server)
    }
}

fn dedupe_notes(notes: Vec<Record>) -> Vec<Record> {
    let mut latest: Vec<Record> = Vec::new();
    let mut indices = BTreeMap::new();
    for note in notes {
        let id = note["id"].as_str().unwrap_or_default();
        let index = *indices.entry(id.to_owned()).or_insert(latest.len());
        if index == latest.len() {
            latest.push(note);
        } else if change(&note) > change(&latest[index]) {
            latest[index] = note;
        }
    }
    latest
}

fn merge_book(client: &Record, server: &Record) -> Record {
    let row = row_wins(client, server);
    let mut merged = if row { client.clone() } else { server.clone() };
    let status =
        stamp(client, "reading_status_updated_at") >= stamp(server, "reading_status_updated_at");
    let cover = stamp(client, "cover_updated_at") >= stamp(server, "cover_updated_at");
    let metadata =
        match stamp(client, "metadata_updated_at").cmp(&stamp(server, "metadata_updated_at")) {
            std::cmp::Ordering::Equal => row,
            ordering => ordering.is_gt(),
        };
    let has_group = |book: &Record| {
        ["group_id", "group_name"]
            .iter()
            .any(|key| text(book, key).is_some_and(|value| !value.is_empty()))
    };
    let group = match stamp(client, "group_updated_at").cmp(&stamp(server, "group_updated_at")) {
        std::cmp::Ordering::Equal if has_group(client) != has_group(server) => has_group(client),
        std::cmp::Ordering::Equal => row,
        ordering => ordering.is_gt(),
    };
    copy_fields(
        &mut merged,
        if status { client } else { server },
        &["reading_status", "reading_status_updated_at"],
    );
    copy_fields(
        &mut merged,
        if cover { client } else { server },
        &["cover_hash", "cover_updated_at"],
    );
    copy_fields(
        &mut merged,
        if group { client } else { server },
        &["group_id", "group_name", "group_updated_at"],
    );
    copy_fields(
        &mut merged,
        if metadata { client } else { server },
        &["title", "author", "tags", "metadata", "metadata_updated_at"],
    );
    if merged.get("metadata").is_none_or(Value::is_null) {
        if let Some(value) = (if metadata { server } else { client })
            .get("metadata")
            .filter(|value| !value.is_null())
        {
            merged.insert("metadata".into(), value.clone());
        }
    }
    copy_fields(&mut merged, server, &["synced_at"]);
    if !merged.contains_key("uploaded_at") {
        copy_fields(&mut merged, server, &["uploaded_at"]);
    }
    merged
}

fn copy_fields(target: &mut Record, source: &Record, keys: &[&str]) {
    for &key in keys {
        if let Some(value) = source.get(key) {
            target.insert(key.into(), value.clone());
        } else if target.get(key).is_some_and(|value| !value.is_null()) {
            // Represent explicit clears so clients can replace an existing field.
            target.insert(key.into(), Value::Null);
        }
    }
}

fn as_record(value: Value) -> Record {
    match value {
        Value::Object(record) => record,
        _ => unreachable!("constructed a record object"),
    }
}

fn parse_record(value: String) -> Result<Record> {
    serde_json::from_str(&value).map_err(Error::internal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_and_row_clocks_compare_at_millisecond_precision() {
        let client = as_record(json!({
            "updated_at": "2026-11-05T10:00:00.12399Z",
            "reading_status": "finished",
            "reading_status_updated_at": "2026-11-05T10:00:00.12321Z",
            "metadata": null,
            "metadata_updated_at": "2026-11-05T11:00:00.123Z",
            "title": "updated metadata"
        }));
        let server = as_record(json!({
            "updated_at": "2026-11-05T18:00:00.123+08:00",
            "reading_status": "reading",
            "reading_status_updated_at": "2026-11-05T10:00:00.123Z",
            "metadata": "{\"description\":\"keep\"}",
            "metadata_updated_at": "2026-11-05T10:00:00.123Z",
            "title": "previous metadata",
            "progress": [1, 10]
        }));
        let row = merge_book(&client, &server);
        assert_eq!(row["updated_at"], server["updated_at"]);
        assert_eq!(row["progress"], server["progress"]);
        assert_eq!(row["reading_status"], "finished");
        assert_eq!(row["title"], "updated metadata");
        assert_eq!(row["metadata"], server["metadata"]);
    }
}
