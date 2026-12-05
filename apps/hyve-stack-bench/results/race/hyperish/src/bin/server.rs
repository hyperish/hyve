//! The backend: `hyve dev` runs it with a local database; `cargo run
//! --features server --bin notes-server` uses `[orbic] database_url` in
//! hyve.toml. It listens on `APP_ADDR` (default `127.0.0.1:4617`).

use orbic::{Cache, Db, Migrations};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let db = Db::from_config().await?;
    db.migrate(&Migrations::from_dir("migrations".as_ref())?)
        .await?;
    #[cfg(feature = "cache-redis")]
    let cache = Cache::from_env().await?;
    #[cfg(not(feature = "cache-redis"))]
    let cache = {
        let replicas = std::env::var("HYPERISH_ORBIC_REPLICAS").unwrap_or_else(|_| "1".into());
        if replicas.parse::<u32>()? != 1 || std::env::var_os("HYPERISH_ORBIC_CACHE_URL").is_some() {
            return Err("build with --features cache-redis,orbic/cache-redis for a shared cache".into());
        }
        Cache::in_memory()
    };
    let addr = std::env::var("APP_ADDR").unwrap_or_else(|_| "127.0.0.1:4617".into());
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    println!(
        "notes backend on http://{}/v1 (Ctrl-C stops)",
        listener.local_addr()?
    );
    let create_limit = notes::create_limit_from_env();
    orbic::serve(notes::backend(db, cache, create_limit), listener, async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await?;
    Ok(())
}
