use std::net::SocketAddr;
use std::path::PathBuf;

use clap::Parser;
use tbd_storage::Engine;

#[derive(Parser)]
#[command(about = "Run the tbd database server")]
struct Args {
    /// Directory holding the database files (created if missing).
    #[arg(long, default_value = "./data")]
    data: PathBuf,
    /// Address to listen on.
    #[arg(long, default_value = "127.0.0.1:7878")]
    listen: SocketAddr,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let engine = Engine::open(&args.data)?;
    let listener = tokio::net::TcpListener::bind(args.listen).await?;
    eprintln!(
        "tbd listening on grpc://{} (data in {})",
        listener.local_addr()?,
        args.data.display()
    );
    tbd_server::serve(engine, listener).await?;
    Ok(())
}
