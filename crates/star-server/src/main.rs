use star_server::{ServerOptions, start_server};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "star_server=info,tower_http=info".into()),
        )
        .init();

    let server = start_server(ServerOptions::default()).await?;
    println!("Star Code daemon running at {}", server.url);
    server.wait().await
}
