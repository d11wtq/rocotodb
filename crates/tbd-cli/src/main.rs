use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use tbd_cli::{Client, ends_with_terminator, render};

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
async fn main() -> ExitCode {
    let args = Args::parse();

    // Read the script first, so a bad path never opens a session.
    let script = match &args.file {
        None => None,
        Some(path) => match std::fs::read_to_string(path) {
            Ok(s) => Some(s),
            Err(e) => {
                eprintln!("cannot read {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
        },
    };

    let mut client = match Client::connect(&args.url).await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };

    let ok = match script {
        Some(script) => run(&mut client, &script).await,
        None => shell(&mut client).await,
    };
    // Always close, so the server drops the session and rolls back any
    // transaction the script left open.
    client.close().await.ok();
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Reads statements from stdin until EOF. Returns false if input was piped
/// and any statement failed; an interactive session just reports errors.
async fn shell(client: &mut Client) -> bool {
    let stdin = std::io::stdin();
    let interactive = stdin.is_terminal();
    let mut ok = true;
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
        // Send once the input ends with a `;` that terminates a statement
        // (not one inside a string literal or a comment).
        if ends_with_terminator(&buf) {
            ok &= run(client, &buf).await;
            buf.clear();
        }
    }
    if !buf.trim().is_empty() {
        ok &= run(client, &buf).await;
    }
    ok || interactive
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
