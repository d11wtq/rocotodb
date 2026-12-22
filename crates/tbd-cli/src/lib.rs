//! A client for the tbd server.
//!
//! Deliberately independent of the server-side crates: it speaks only the
//! Flight protocol documented in `tbd-server`, as any other client would.

use arrow::record_batch::RecordBatch;
use arrow_flight::{Action, FlightClient, Ticket};
use futures::TryStreamExt;
use tonic::transport::Channel;

const SESSION_HEADER: &str = "x-tbd-session";

/// The result of one statement.
#[derive(Debug)]
pub enum Response {
    Done(String),
    Relation {
        heading: String,
        batches: Vec<RecordBatch>,
    },
}

#[derive(Debug)]
pub struct ClientError(pub String);

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ClientError {}

impl From<arrow_flight::error::FlightError> for ClientError {
    fn from(e: arrow_flight::error::FlightError) -> Self {
        match e {
            // Server-side diagnostics arrive as the status message; show
            // them as-is rather than wrapped in gRPC noise.
            arrow_flight::error::FlightError::Tonic(status) => {
                ClientError(status.message().to_string())
            }
            other => ClientError(other.to_string()),
        }
    }
}

pub struct Client {
    flight: FlightClient,
}

impl Client {
    /// Connects to `url` (e.g. `http://127.0.0.1:7878`) and opens a session.
    pub async fn connect(url: &str) -> Result<Client, ClientError> {
        let channel = Channel::from_shared(url.to_string())
            .map_err(|e| ClientError(e.to_string()))?
            .connect()
            .await
            .map_err(|e| ClientError(format!("cannot connect to {url}: {e}")))?;
        let mut flight = FlightClient::new(channel);
        let session = flight.handshake(Vec::<u8>::new()).await?;
        let session =
            String::from_utf8(session.to_vec()).map_err(|e| ClientError(e.to_string()))?;
        flight.add_header(SESSION_HEADER, &session)?;
        Ok(Client { flight })
    }

    /// Executes a script. Returns the responses of the statements that ran
    /// and, if one failed, its error (statements after it did not run).
    pub async fn execute(&mut self, script: &str) -> (Vec<Response>, Option<ClientError>) {
        let mut out = Vec::new();
        let action = Action::new("execute", script.to_string());
        let mut stream = match self.flight.do_action(action).await {
            Ok(s) => s,
            Err(e) => return (out, Some(e.into())),
        };
        loop {
            let body = match stream.try_next().await {
                Ok(Some(body)) => body,
                Ok(None) => return (out, None),
                Err(e) => return (out, Some(e.into())),
            };
            match self.response(&body).await {
                Ok(r) => out.push(r),
                Err(e) => return (out, Some(e)),
            }
        }
    }

    async fn response(&mut self, body: &[u8]) -> Result<Response, ClientError> {
        let v: serde_json::Value =
            serde_json::from_slice(body).map_err(|e| ClientError(format!("bad response: {e}")))?;
        let field = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        match v["kind"].as_str() {
            Some("done") => Ok(Response::Done(field("message"))),
            Some("relation") => {
                let ticket = Ticket::new(field("ticket"));
                let batches = self.flight.do_get(ticket).await?.try_collect().await?;
                Ok(Response::Relation {
                    heading: field("heading"),
                    batches,
                })
            }
            _ => Err(ClientError(format!("unexpected response: {v}"))),
        }
    }

    pub async fn close(mut self) -> Result<(), ClientError> {
        let mut s = self.flight.do_action(Action::new("close", "")).await?;
        while s.try_next().await?.is_some() {}
        Ok(())
    }
}

/// Whether `input` ends with a statement terminator: a `;` outside string
/// literals and `//` comments, followed by nothing but whitespace and
/// comments. The shell uses this to decide when to send what it has read.
///
/// An `OPERATOR` definition has `;` inside it, so it ends only at the `;`
/// after `END OPERATOR`.
///
/// This mirrors the lexer's rules for strings, comments and words only; the
/// client deliberately does not depend on the server's parser.
pub fn ends_with_terminator(input: &str) -> bool {
    let mut terminated = false;
    // The statement's words so far, while it may still be an OPERATOR.
    let mut words: Vec<String> = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                terminated = false;
                // Skip the string literal, honouring backslash escapes.
                while let Some(c) = chars.next() {
                    match c {
                        '\\' => {
                            chars.next();
                        }
                        '"' => break,
                        _ => {}
                    }
                }
            }
            '/' if chars.peek() == Some(&'/') => {
                // Skip the comment, up to (not including) the newline.
                while chars.next_if(|&c| c != '\n').is_some() {}
            }
            ';' => {
                let in_operator = words.first().is_some_and(|w| w == "OPERATOR");
                terminated = !in_operator || words.ends_with(&["END".into(), "OPERATOR".into()]);
                if terminated {
                    words.clear();
                }
            }
            c if c.is_whitespace() => {}
            c => {
                terminated = false;
                if c.is_alphanumeric() || c == '_' {
                    let mut w = String::from(c);
                    while let Some(c) = chars.next_if(|c| c.is_alphanumeric() || *c == '_') {
                        w.push(c);
                    }
                    words.push(w);
                } else {
                    words.push(c.into());
                }
            }
        }
    }
    terminated
}

/// Renders a response for display.
pub fn render(r: &Response) -> String {
    match r {
        Response::Done(msg) => msg.clone(),
        Response::Relation { heading, batches } => {
            let rows: usize = batches.iter().map(|b| b.num_rows()).sum();
            let table = arrow::util::pretty::pretty_format_batches(batches)
                .map(|t| t.to_string())
                .unwrap_or_else(|e| format!("<cannot display: {e}>"));
            // pretty_format_batches prints nothing for zero batches.
            let table = if batches.is_empty() {
                String::new()
            } else {
                table + "\n"
            };
            format!(
                "{table}RELATION {heading}: {rows} tuple{}",
                if rows == 1 { "" } else { "s" }
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ends_with_terminator as ends;

    #[test]
    fn statement_terminators() {
        assert!(ends("Users;\n"));
        assert!(ends("Users; // trailing comment\n"));
        assert!(!ends("Users"));
        assert!(!ends("RELATION {\n// Note;\n"));
        assert!(!ends("RELATION { TUPLE { s \"a;\n"));
        assert!(!ends("RELATION { TUPLE { s \"a;\" } }"));
        assert!(ends("RELATION { TUPLE { s \"a\\\";\" } };"));
        assert!(ends("RELATION {\n// Note;\nTUPLE { id 1 }\n};\n"));
    }

    #[test]
    fn operator_definitions_end_at_end_operator() {
        let header = "OPERATOR F (X INTEGER) RETURNS INTEGER;\n";
        let body = "  RETURN X + 1;\n";
        assert!(!ends(header));
        assert!(!ends(&format!("{header}{body}")));
        assert!(!ends(&format!("{header}{body}END OPERATOR")));
        assert!(ends(&format!("{header}{body}END OPERATOR;\n")));
        assert!(ends(&format!(
            "Users;\n{header}{body}END OPERATOR; // done\n"
        )));
        assert!(ends(&format!("{header}{body}END OPERATOR;\nUsers;")));
        assert!(!ends(&format!("{header}{body}END OPERATOR;\n{header}")));
        // Only the statement's first word counts.
        assert!(ends("Users WHERE OPERATOR = 1;"));
    }
}
