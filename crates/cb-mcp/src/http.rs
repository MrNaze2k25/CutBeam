//! HTTP on this computer only.
//!
//! `POST /mcp` answers with JSON. Older clients can open `GET /sse` and post to
//! the address they receive there.

use crate::server::{HEADER_MISMATCH, META_VERSION, MODERN, McpServer, error_message};
use serde_json::Value;
use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

const MAX_HEAD: u64 = 32 * 1024;
const MAX_BODY: usize = 32 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 32;
const PATIENCE: Duration = Duration::from_secs(20);

struct Shared {
    server: McpServer,
    token: Option<String>,
    port: u16,
    stop: AtomicBool,
    connections: AtomicUsize,
    /// Open event streams by session.
    streams: Mutex<HashMap<String, Sender<String>>>,
}

/// Stops when dropped.
pub struct HttpServer {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

/// 128 unpredictable bits: `RandomState` is seeded by the operating system.
pub fn new_token() -> String {
    let part = || RandomState::new().hash_one(std::time::SystemTime::now());
    format!("{:016x}{:016x}", part(), part())
}

impl HttpServer {
    /// Listens on `127.0.0.1`. Port 0 picks a free one.
    pub fn start(server: McpServer, port: u16, token: Option<String>) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        let shared = Arc::new(Shared {
            server,
            token: token.filter(|t| !t.is_empty()),
            port: listener.local_addr()?.port(),
            stop: AtomicBool::new(false),
            connections: AtomicUsize::new(0),
            streams: Mutex::default(),
        });
        let state = Arc::clone(&shared);
        let thread = std::thread::spawn(move || accept(&listener, &state));
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    pub fn port(&self) -> u16 {
        self.shared.port
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.shared.port)
    }

    pub fn address(&self) -> SocketAddr {
        (Ipv4Addr::LOCALHOST, self.shared.port).into()
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            // Only fails if the thread panicked; there is nothing to save.
            let _ = thread.join();
        }
    }
}

fn accept(listener: &TcpListener, shared: &Arc<Shared>) {
    while !shared.stop.load(Ordering::Relaxed) {
        let Ok((stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(15));
            continue;
        };
        if shared.connections.load(Ordering::Relaxed) >= MAX_CONNECTIONS {
            let _ = respond(&stream, 503, "text/plain", "too many connections", "");
            continue;
        }
        shared.connections.fetch_add(1, Ordering::Relaxed);
        let state = Arc::clone(shared);
        std::thread::spawn(move || {
            // A client that leaves early is not a problem.
            let _ = serve(&stream, &state);
            state.connections.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

struct HttpRequest {
    method: String,
    path: String,
    query: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl HttpRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
}

/// `Err` holds the status to answer.
fn read_request(stream: &TcpStream) -> io::Result<Result<HttpRequest, u16>> {
    let mut reader = BufReader::new(stream);
    let mut head = Read::by_ref(&mut reader).take(MAX_HEAD);
    let mut line = String::new();
    head.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return Ok(Err(400));
    };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut request = HttpRequest {
        method: method.to_owned(),
        path: path.to_owned(),
        query: query.to_owned(),
        headers: HashMap::new(),
        body: Vec::new(),
    };
    loop {
        let mut line = String::new();
        if head.read_line(&mut line)? == 0 {
            // The head is cut short or too long.
            return Ok(Err(431));
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Ok(Err(400));
        };
        request
            .headers
            .insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
    }
    if request.method == "POST" {
        let Some(length) = request.header("content-length") else {
            return Ok(Err(411));
        };
        let Ok(length) = length.parse::<usize>() else {
            return Ok(Err(400));
        };
        if length > MAX_BODY {
            return Ok(Err(413));
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        request.body = body;
    }
    Ok(Ok(request))
}

fn respond(
    mut stream: &TcpStream,
    status: u16,
    kind: &str,
    body: &str,
    extra: &str,
) -> io::Result<()> {
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Content Too Large",
        431 => "Request Header Fields Too Large",
        _ => "Service Unavailable",
    };
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n{extra}\r\n{body}",
        body.len()
    )?;
    stream.flush()
}

fn plain(stream: &TcpStream, status: u16, text: &str) -> io::Result<()> {
    respond(stream, status, "text/plain; charset=utf-8", text, "")
}

/// True for this computer's names, with or without the port.
fn is_local(authority: &str, port: u16) -> bool {
    let name = authority
        .strip_suffix(&format!(":{port}"))
        .unwrap_or(authority);
    matches!(name, "127.0.0.1" | "localhost")
}

/// A web page must not reach the server through the browser. Any port is fine:
/// local tools have their own.
fn is_local_origin(origin: &str) -> bool {
    let host = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"));
    let Some(host) = host else {
        return false;
    };
    let name = match host.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    };
    matches!(name, "127.0.0.1" | "localhost")
}

/// Takes the same time whatever the first wrong byte is.
fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

fn serve(stream: &TcpStream, shared: &Shared) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let request = match read_request(stream)? {
        Ok(request) => request,
        Err(status) => return plain(stream, status, "bad request"),
    };
    if !request
        .header("host")
        .is_some_and(|h| is_local(h, shared.port))
        || !request.header("origin").is_none_or(is_local_origin)
    {
        return plain(stream, 403, "this server only answers local programs");
    }
    if let Some(token) = &shared.token {
        let given = request
            .header("authorization")
            .and_then(|a| a.strip_prefix("Bearer "));
        if !given.is_some_and(|g| same_secret(g.trim(), token)) {
            return respond(
                stream,
                401,
                "text/plain",
                "missing or wrong token",
                "WWW-Authenticate: Bearer\r\n",
            );
        }
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("POST", "/mcp") => post(stream, shared, &request),
        ("GET", "/sse") => event_stream(stream, shared),
        ("POST", "/messages") => post_to_stream(stream, shared, &request),
        (_, "/mcp") => respond(stream, 405, "text/plain", "use POST", "Allow: POST\r\n"),
        _ => plain(stream, 404, "not found"),
    }
}

fn post(stream: &TcpStream, shared: &Shared, request: &HttpRequest) -> io::Result<()> {
    let json = |status, body: &str| respond(stream, status, "application/json", body, "");
    let Ok(message) = serde_json::from_slice::<Value>(&request.body) else {
        let answer = shared.server.handle_text("").unwrap_or_default();
        return json(400, &answer);
    };
    if let Some(problem) = check_headers(request, &message) {
        let id = message.get("id").unwrap_or(&Value::Null);
        let answer = error_message(id, HEADER_MISMATCH, problem);
        return json(400, &answer.to_string());
    }
    let modern = meta_version(&message).is_some();
    match shared.server.handle(&message) {
        None => respond(stream, 202, "application/json", "", ""),
        Some(answer) => {
            let status = match answer.pointer("/error/code").and_then(Value::as_i64) {
                Some(-32601) if modern => 404,
                Some(-32022 | -32600) => 400,
                _ => 200,
            };
            json(status, &answer.to_string())
        }
    }
}

fn meta_version(message: &Value) -> Option<&str> {
    message
        .get("params")?
        .get("_meta")?
        .get(META_VERSION)?
        .as_str()
}

/// The current revision repeats parts of the message in headers.
fn check_headers(request: &HttpRequest, message: &Value) -> Option<&'static str> {
    let header = request.header("mcp-protocol-version");
    let Some(version) = meta_version(message) else {
        return (header == Some(MODERN)).then_some("the protocol version is missing in _meta");
    };
    if header != Some(version) {
        return Some("MCP-Protocol-Version does not match the message");
    }
    let method = message.get("method").and_then(Value::as_str);
    if request.header("mcp-method") != method {
        return Some("Mcp-Method does not match the message");
    }
    let name = message.pointer("/params/name").and_then(Value::as_str);
    if method == Some("tools/call") && request.header("mcp-name") != name {
        return Some("Mcp-Name does not match the message");
    }
    None
}

fn event_stream(mut stream: &TcpStream, shared: &Shared) -> io::Result<()> {
    let session = new_token();
    let (sender, receiver) = channel::<String>();
    let streams = || {
        shared
            .streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    };
    streams().insert(session.clone(), sender);
    let mut run = || -> io::Result<()> {
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\nevent: endpoint\ndata: /messages?session={session}\n\n"
        )?;
        stream.flush()?;
        let mut quiet = Duration::ZERO;
        const TICK: Duration = Duration::from_millis(250);
        while !shared.stop.load(Ordering::Relaxed) {
            match receiver.recv_timeout(TICK) {
                Ok(answer) => {
                    write!(stream, "event: message\ndata: {answer}\n\n")?;
                    stream.flush()?;
                    quiet = Duration::ZERO;
                }
                Err(RecvTimeoutError::Timeout) => {
                    quiet += TICK;
                    if quiet >= Duration::from_secs(10) {
                        // Finds out when the client is gone.
                        stream.write_all(b": still here\n\n")?;
                        stream.flush()?;
                        quiet = Duration::ZERO;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        Ok(())
    };
    let result = run();
    streams().remove(&session);
    result
}

fn post_to_stream(stream: &TcpStream, shared: &Shared, request: &HttpRequest) -> io::Result<()> {
    let session = request.query.strip_prefix("session=").unwrap_or("");
    let sender = shared
        .streams
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(session)
        .cloned();
    let Some(sender) = sender else {
        return plain(stream, 404, "unknown session");
    };
    let text = String::from_utf8_lossy(&request.body);
    if let Some(answer) = shared.server.handle_text(&text) {
        // The stream may close in between; the client will reconnect.
        let _ = sender.send(answer);
    }
    plain(stream, 202, "accepted")
}
