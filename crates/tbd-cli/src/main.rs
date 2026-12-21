use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;

use clap::Parser;
use tbd_cli::{Client, render};

#[derive(Parser)]
#[command(about = "Interactive shell for the tbd database")]
struct Args {
    /// Server URL.
    #[arg(long, default_value = "http://127.0.0.1:7878")]
    url: String,
    /// Run a script file and exit, instead of starting the shell.
    file: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let args = Args::parse();
    let mut client = match Client::connect(&args.url).await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return std::process::ExitCode::FAILURE;
        }
    };

    if let Some(path) = args.file {
        let script = match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("cannot read {}: {e}", path.display());
                return std::process::ExitCode::FAILURE;
            }
        };
        return if run(&mut client, &script).await {
            std::process::ExitCode::SUCCESS
        } else {
            std::process::ExitCode::FAILURE
        };
    }

    // Shell: accumulate lines until one ends with `;`, then send them.
    let stdin = std::io::stdin();
    let interactive = stdin.is_terminal();
    let mut buf = String::new();
    loop {
        if interactive {
            print!("{}", if buf.is_empty() { "tbd> " } else { "...> " });
            std::io::stdout().flush().ok();
        }
        let mut line = String::new();
        match stdin.lock().read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        buf.push_str(&line);
        if line.trim_end().ends_with(';') {
            run(&mut client, &buf).await;
            buf.clear();
        }
    }
    if !buf.trim().is_empty() {
        run(&mut client, &buf).await;
    }
    client.close().await.ok();
    std::process::ExitCode::SUCCESS
}

/// Runs a script, printing results. Returns false if a statement failed.
async fn run(client: &mut Client, script: &str) -> bool {
    let (responses, err) = client.execute(script).await;
    for r in &responses {
        println!("{}\n", render(r));
    }
    match err {
        Some(e) => {
            eprintln!("{e}");
            false
        }
        None => true,
    }
}
