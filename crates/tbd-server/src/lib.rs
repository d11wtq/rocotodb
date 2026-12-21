//! The tbd network server, speaking Arrow Flight over gRPC.
//!
//! # Protocol
//!
//! Flight is a generic data transport, so we define a small protocol on top:
//!
//! 1. **Handshake** opens a session. The response payload is the session id,
//!    which the client sends on every later call in the `x-tbd-session`
//!    header. A session holds at most one open transaction.
//! 2. **DoAction `execute`** runs a script (one or more `;`-separated
//!    statements, as UTF-8 in the action body). It streams one JSON result
//!    per statement:
//!    - `{"kind":"done","message":"..."}` for commands;
//!    - `{"kind":"relation","ticket":"...","heading":"..."}` for queries.
//!
//!    If a statement fails, the stream ends with an error status whose
//!    message is a rendered diagnostic. Statements before it have taken
//!    effect (autocommit), or remain in the open transaction.
//! 3. **DoGet** with a relation's ticket streams its tuples as Arrow record
//!    batches. Each ticket can be fetched once, and only by the session that
//!    produced it (the `x-tbd-session` header is required here too). Tickets
//!    are random and carry no session authority of their own.
//! 4. **DoAction `close`** ends the session, rolling back any transaction.
//!    It waits for an `execute` already running in the session to finish,
//!    and nothing runs in the session after it returns.
//!
//! PoC shortcut: there is no authentication. Anyone who can reach the
//! listener can open a session with full access to the database, so the
//! server binds to loopback by default.
//!
//! PoC shortcut: query results are materialised in the session until the
//! client fetches them, rather than streamed straight from execution.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use arrow_flight::encode::FlightDataEncoderBuilder;
use arrow_flight::flight_service_server::{FlightService, FlightServiceServer};
use arrow_flight::{
    Action, ActionType, Criteria, Empty, FlightData, FlightDescriptor, FlightInfo,
    HandshakeRequest, HandshakeResponse, PollInfo, PutResult, SchemaResult, Ticket,
};
use futures::stream::{self, BoxStream, TryStreamExt};
use tbd_exec::arrow::datatypes::SchemaRef;
use tbd_exec::arrow::record_batch::RecordBatch;
use tbd_exec::{Outcome, Session};
use tbd_storage::Engine;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::{Request, Response, Status, Streaming};

pub const SESSION_HEADER: &str = "x-tbd-session";

/// Serves the Flight protocol on `listener` until the process exits.
pub async fn serve(
    engine: Arc<Engine>,
    listener: TcpListener,
) -> Result<(), tonic::transport::Error> {
    tonic::transport::Server::builder()
        .add_service(FlightServiceServer::new(TbdFlightService::new(engine)))
        .serve_with_incoming(TcpListenerStream::new(listener))
        .await
}

struct SessionState {
    session: Session,
    results: HashMap<String, (SchemaRef, Vec<RecordBatch>)>,
    /// Set by `close` while holding the state lock; requests that were
    /// already waiting for the lock see it and do nothing.
    closed: bool,
}

pub struct TbdFlightService {
    engine: Arc<Engine>,
    sessions: Mutex<HashMap<String, Arc<tokio::sync::Mutex<SessionState>>>>,
}

impl TbdFlightService {
    pub fn new(engine: Arc<Engine>) -> Self {
        TbdFlightService {
            engine,
            sessions: Mutex::new(HashMap::new()),
        }
    }

    fn session<T>(
        &self,
        req: &Request<T>,
    ) -> Result<(String, Arc<tokio::sync::Mutex<SessionState>>), Status> {
        let id = req
            .metadata()
            .get(SESSION_HEADER)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| Status::unauthenticated("no session: perform a handshake first"))?;
        self.lookup(id)
    }

    fn lookup(&self, id: &str) -> Result<(String, Arc<tokio::sync::Mutex<SessionState>>), Status> {
        let sessions = self.sessions.lock().unwrap();
        let s = sessions
            .get(id)
            .cloned()
            .ok_or_else(|| Status::not_found(format!("unknown session `{id}`")))?;
        Ok((id.to_string(), s))
    }

    async fn execute(
        &self,
        req: &Request<Action>,
    ) -> Result<Vec<Result<arrow_flight::Result, Status>>, Status> {
        let (_, state) = self.session(req)?;
        let source = std::str::from_utf8(&req.get_ref().body)
            .map_err(|_| Status::invalid_argument("script is not valid UTF-8"))?;
        let statements = tbd_lang::parse(source)
            .map_err(|e| Status::invalid_argument(tbd_lang::render(source, e.span, &e.message)))?;

        let mut state = state.lock().await;
        if state.closed {
            return Err(closed());
        }
        let mut out = Vec::new();
        for stmt in &statements {
            let body = match state.session.execute(stmt).await {
                Ok(Outcome::Done(message)) => {
                    serde_json::json!({ "kind": "done", "message": message })
                }
                Ok(Outcome::Relation { heading, batches }) => {
                    let ticket = uuid::Uuid::new_v4().to_string();
                    let schema = tbd_exec::schema_for(&heading);
                    state.results.insert(ticket.clone(), (schema, batches));
                    serde_json::json!({ "kind": "relation", "ticket": ticket, "heading": heading.to_string() })
                }
                Err(e) => {
                    let message = match e.span() {
                        Some(span) => tbd_lang::render(source, span, &e.to_string()),
                        None => format!("error: {e}"),
                    };
                    out.push(Err(Status::failed_precondition(message)));
                    break;
                }
            };
            out.push(Ok(arrow_flight::Result {
                body: body.to_string().into(),
            }));
        }
        Ok(out)
    }
}

fn closed() -> Status {
    Status::not_found("session is closed")
}

type Stream<T> = Pin<Box<dyn futures::Stream<Item = Result<T, Status>> + Send + 'static>>;

fn unimplemented<T>(what: &str) -> Result<T, Status> {
    Err(Status::unimplemented(format!(
        "{what} is not supported by tbd"
    )))
}

#[tonic::async_trait]
impl FlightService for TbdFlightService {
    type HandshakeStream = Stream<HandshakeResponse>;
    type ListFlightsStream = Stream<FlightInfo>;
    type DoGetStream = Stream<FlightData>;
    type DoPutStream = Stream<PutResult>;
    type DoExchangeStream = Stream<FlightData>;
    type DoActionStream = Stream<arrow_flight::Result>;
    type ListActionsStream = Stream<ActionType>;

    async fn handshake(
        &self,
        _req: Request<Streaming<HandshakeRequest>>,
    ) -> Result<Response<Self::HandshakeStream>, Status> {
        let id = uuid::Uuid::new_v4().to_string();
        let state = SessionState {
            session: Session::new(self.engine.clone()),
            results: HashMap::new(),
            closed: false,
        };
        self.sessions
            .lock()
            .unwrap()
            .insert(id.clone(), Arc::new(tokio::sync::Mutex::new(state)));
        let resp = HandshakeResponse {
            protocol_version: 0,
            payload: id.into_bytes().into(),
        };
        Ok(Response::new(Box::pin(stream::iter([Ok(resp)]))))
    }

    async fn do_action(
        &self,
        req: Request<Action>,
    ) -> Result<Response<Self::DoActionStream>, Status> {
        match req.get_ref().r#type.as_str() {
            "execute" => {
                let results = self.execute(&req).await?;
                Ok(Response::new(Box::pin(stream::iter(results))))
            }
            "close" => {
                let (id, state) = self.session(&req)?;
                // Taking the state lock waits for any running execute. Once
                // closed is set, nothing else runs in this session, and the
                // session (with any open transaction) is dropped: rolled back.
                let mut state = state.lock().await;
                if state.closed {
                    return Err(closed());
                }
                state.closed = true;
                state.results.clear();
                self.sessions.lock().unwrap().remove(&id);
                Ok(Response::new(Box::pin(stream::empty())))
            }
            other => Err(Status::invalid_argument(format!(
                "unknown action `{other}`"
            ))),
        }
    }

    async fn list_actions(
        &self,
        _req: Request<Empty>,
    ) -> Result<Response<Self::ListActionsStream>, Status> {
        let actions = [
            (
                "execute",
                "Execute a Tutorial D script; streams one JSON result per statement",
            ),
            (
                "close",
                "Close the session, rolling back any open transaction",
            ),
        ]
        .map(|(t, d)| {
            Ok(ActionType {
                r#type: t.into(),
                description: d.into(),
            })
        });
        Ok(Response::new(Box::pin(stream::iter(actions))))
    }

    async fn do_get(&self, req: Request<Ticket>) -> Result<Response<Self::DoGetStream>, Status> {
        let ticket = std::str::from_utf8(&req.get_ref().ticket)
            .map_err(|_| Status::invalid_argument("bad ticket"))?
            .to_string();
        let (_, state) = self.session(&req)?;
        let mut state = state.lock().await;
        if state.closed {
            return Err(closed());
        }
        let (schema, batches) = state
            .results
            .remove(&ticket)
            .ok_or_else(|| Status::not_found("unknown or already fetched ticket"))?;
        drop(state);
        let stream = FlightDataEncoderBuilder::new()
            .with_schema(schema)
            .build(stream::iter(batches.into_iter().map(Ok)))
            .map_err(|e| Status::internal(e.to_string()));
        Ok(Response::new(Box::pin(stream) as BoxStream<'static, _>))
    }

    async fn list_flights(
        &self,
        _req: Request<Criteria>,
    ) -> Result<Response<Self::ListFlightsStream>, Status> {
        unimplemented("ListFlights")
    }

    async fn get_flight_info(
        &self,
        _req: Request<FlightDescriptor>,
    ) -> Result<Response<FlightInfo>, Status> {
        unimplemented("GetFlightInfo")
    }

    async fn poll_flight_info(
        &self,
        _req: Request<FlightDescriptor>,
    ) -> Result<Response<PollInfo>, Status> {
        unimplemented("PollFlightInfo")
    }

    async fn get_schema(
        &self,
        _req: Request<FlightDescriptor>,
    ) -> Result<Response<SchemaResult>, Status> {
        unimplemented("GetSchema")
    }

    async fn do_put(
        &self,
        _req: Request<Streaming<FlightData>>,
    ) -> Result<Response<Self::DoPutStream>, Status> {
        unimplemented("DoPut")
    }

    async fn do_exchange(
        &self,
        _req: Request<Streaming<FlightData>>,
    ) -> Result<Response<Self::DoExchangeStream>, Status> {
        unimplemented("DoExchange")
    }
}
