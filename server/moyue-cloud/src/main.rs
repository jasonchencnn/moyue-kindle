use std::{env, error::Error, path::PathBuf, time::Duration};

use moyue_cloud::{router, Config, UploadTimeouts, ZLibraryConfig, DEFAULT_QUOTA_BYTES};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    let bind = env::var("MOYUE_BIND").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let listener = TcpListener::bind(&bind).await?;
    let address = listener.local_addr()?;
    let public_origin = env::var("MOYUE_PUBLIC_ORIGIN").unwrap_or_else(|_| {
        if bind.ends_with(":0") {
            format!("http://{address}")
        } else {
            format!("http://{bind}")
        }
    });
    let defaults = UploadTimeouts::default();
    let zlibrary = zlibrary_config()?;
    let app = router(Config {
        database_url: env::var("DATABASE_URL")
            .unwrap_or_else(|_| "sqlite://moyue-cloud.db?mode=rwc".into()),
        public_origin,
        object_root: env::var_os("MOYUE_OBJECT_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("objects")),
        quota_bytes: env::var("MOYUE_QUOTA_BYTES")
            .unwrap_or_else(|_| DEFAULT_QUOTA_BYTES.to_string())
            .parse()?,
        jwt_secret: env::var("MOYUE_JWT_SECRET")?.into_bytes(),
        storage_secret: env::var("MOYUE_STORAGE_SECRET")?.into_bytes(),
        upload_timeouts: UploadTimeouts {
            idle: Duration::from_secs(
                env::var("MOYUE_UPLOAD_IDLE_TIMEOUT_SECS")
                    .unwrap_or_else(|_| defaults.idle.as_secs().to_string())
                    .parse()?,
            ),
            total: Duration::from_secs(
                env::var("MOYUE_UPLOAD_TOTAL_TIMEOUT_SECS")
                    .unwrap_or_else(|_| defaults.total.as_secs().to_string())
                    .parse()?,
            ),
        },
        zlibrary,
    })
    .await?;
    eprintln!("moyue-cloud listening on {address}");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown())
        .await?;
    Ok(())
}

fn zlibrary_config() -> Result<ZLibraryConfig, Box<dyn Error + Send + Sync>> {
    let mut config = ZLibraryConfig::default();
    if let Ok(list) = env::var("MOYUE_ZLIBRARY_ENTRIES") {
        let items: Vec<String> = list
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(String::from)
            .collect();
        if !items.is_empty() {
            config.entries = Some(items);
        }
    }
    if let Ok(value) = env::var("MOYUE_ZLIBRARY_TTL_SECS") {
        config.ttl = Duration::from_secs(value.trim().parse()?);
    }
    if let Ok(value) = env::var("MOYUE_ZLIBRARY_PROBE") {
        config.probe = match value.trim().to_ascii_lowercase().as_str() {
            "1" | "true" => true,
            "0" | "false" => false,
            _ => return Err("MOYUE_ZLIBRARY_PROBE must be 0, 1, true or false".into()),
        };
    }
    if let Ok(value) = env::var("MOYUE_ZLIBRARY_PROBE_TIMEOUT_MS") {
        config.probe_timeout = Duration::from_millis(value.trim().parse()?);
    }
    Ok(config)
}

async fn shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};

        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {},
                _ = terminate.recv() => {},
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
