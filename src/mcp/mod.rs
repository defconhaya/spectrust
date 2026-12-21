//! An MCP server inside the emulator. An MCP client (for example Claude Code)
//! connects over HTTP and can read and change memory and registers, pause and
//! step, type keys, load files and take screenshots.
//!
//! The protocol is the small part of "Streamable HTTP" that a tool server needs:
//! `POST /mcp` takes one JSON-RPC message and answers with one JSON reply.
//!
//! The server listens on the loopback address only, and refuses requests whose
//! `Origin` or `Host` header is not local (a web page must not be able to drive
//! the emulator). There is no password: anyone who can reach 127.0.0.1 on this
//! computer can use it. It can read and write files with the tools `load_file`
//! and `save_snapshot`, so only run it when you want that.
//!
//! The server runs in its own thread and shares the machine with the front end
//! through `Arc<Mutex<Bus>>`. The front end must lock the bus for each frame and
//! release it before it sleeps, and must skip `Bus::frame` while `Control::paused`
//! is set.

mod screenshot;
mod tools;

use std::io::Read;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::bus::Bus;
pub use crate::control::Control;


const SUPPORTED_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const MAX_BODY: u64 = 1 << 20;

/// The MCP message handler. It does not know about HTTP.
pub struct Server {
    bus: Arc<Mutex<Bus>>,
    control: Arc<Control>,
}

impl Server {
    pub fn new(bus: Arc<Mutex<Bus>>, control: Arc<Control>) -> Self {
        Self { bus, control }
    }

    /// Answer one JSON-RPC message. `None` means no reply (a notification).
    pub fn handle(&self, body: &str) -> Option<String> {
        let msg: Value = match serde_json::from_str(body) {
            Ok(v) => v,
            Err(e) => return Some(error(Value::Null, -32700, &format!("parse error: {}", e)).to_string()),
        };
        if msg.is_array() {
            return Some(error(Value::Null, -32600, "batches are not supported").to_string());
        }
        let id = msg.get("id").cloned();
        let Some(method) = msg.get("method").and_then(Value::as_str) else {
            // A reply from the client to a request: nothing to do
            return id.map(|id| error(id, -32600, "invalid request").to_string());
        };
        let Some(id) = id else { return None }; // notification
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let reply = match method {
            "initialize" => {
                let wanted = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
                let version = SUPPORTED_VERSIONS.iter().find(|v| **v == wanted).unwrap_or(&SUPPORTED_VERSIONS[0]);
                ok(id, json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "spectrust", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": "A ZX Spectrum 48K emulator. Use pause and step to debug, \
                        screenshot or screen_text to see the screen, type_text to use the keyboard.",
                }))
            }
            "ping" => ok(id, json!({})),
            "tools/list" => ok(id, json!({ "tools": tools::list() })),
            "tools/call" => {
                let Some(name) = params.get("name").and_then(Value::as_str) else {
                    return Some(error(id, -32602, "missing tool name").to_string());
                };
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                // A poisoned lock means a tool panicked: the machine itself is still usable
                let mut bus = self.bus.lock().unwrap_or_else(|e| e.into_inner());
                // A bug in one tool must not stop the server thread
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    tools::call(name, &args, &mut bus, &self.control)
                }))
                .unwrap_or_else(|_| Err(format!("the tool '{}' failed with an internal error", name)));
                drop(bus);
                match result {
                    Ok(content) => ok(id, json!({ "content": content, "isError": false })),
                    Err(e) => ok(id, json!({ "content": [{ "type": "text", "text": e }], "isError": true })),
                }
            }
            _ => error(id, -32601, &format!("method not found: {}", method)),
        };
        Some(reply.to_string())
    }
}

fn ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// True when `value` (an `Origin` or `Host` header) names this computer.
/// `Origin` is `scheme://host[:port]` and `Host` is `host[:port]`.
fn is_local(value: &str) -> bool {
    let rest = value.split_once("://").map_or(value, |(_, r)| r);
    let authority = rest.split('/').next().unwrap_or("");
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""), // [::1]:8765
        None => authority.split(':').next().unwrap_or(""),
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

/// What to answer to an HTTP request: status, body
fn route(server: &Server, method: &str, url: &str, origin: Option<&str>, host: Option<&str>, body: &str) -> (u16, Option<String>) {
    if url.split('?').next() != Some("/mcp") {
        return (404, None);
    }
    if origin.is_some_and(|o| !is_local(o)) || host.is_some_and(|h| !is_local(h)) {
        return (403, None);
    }
    if method != "POST" {
        return (405, None);
    }
    match server.handle(body) {
        Some(reply) => (200, Some(reply)),
        None => (202, None),
    }
}

/// Start the server in a new thread, listening on 127.0.0.1:`port`.
/// Returns the address, or an error if the port cannot be used.
pub fn start(port: u16, bus: Arc<Mutex<Bus>>, control: Arc<Control>) -> Result<SocketAddr, String> {
    let http = tiny_http::Server::http(("127.0.0.1", port)).map_err(|e| format!("cannot listen on port {}: {}", port, e))?;
    let addr = http.server_addr().to_ip().ok_or("no socket address")?;
    let server = Server::new(bus, control);
    std::thread::Builder::new()
        .name("mcp".into())
        .spawn(move || {
            for mut request in http.incoming_requests() {
                let header = |name: &'static str| {
                    request.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.to_string())
                };
                let (origin, host) = (header("Origin"), header("Host"));
                let method = request.method().as_str().to_string();
                let url = request.url().to_string();
                let mut body = String::new();
                let _ = request.as_reader().take(MAX_BODY).read_to_string(&mut body);
                let (status, reply) = route(&server, &method, &url, origin.as_deref(), host.as_deref(), &body);
                let response = match reply {
                    Some(text) => tiny_http::Response::from_string(text)
                        .with_status_code(status)
                        .with_header(tiny_http::Header::from_bytes("Content-Type", "application/json").unwrap()),
                    None => tiny_http::Response::from_string("").with_status_code(status),
                };
                let _ = request.respond(response);
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(addr)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> Server {
        Server::new(Arc::new(Mutex::new(Bus::new())), Arc::new(Control::default()))
    }

    fn call(s: &Server, msg: Value) -> Value {
        serde_json::from_str(&s.handle(&msg.to_string()).expect("a reply")).unwrap()
    }

    #[test]
    fn initialize_picks_a_supported_version() {
        let s = server();
        let r = call(&s, json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}));
        assert_eq!(r["id"], 1);
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert!(r["result"]["capabilities"]["tools"].is_object());
        let r = call(&s, json!({"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}));
        assert_eq!(r["result"]["protocolVersion"], SUPPORTED_VERSIONS[0]);
    }

    #[test]
    fn notifications_get_no_reply() {
        let s = server();
        assert!(s.handle(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());
    }

    #[test]
    fn bad_messages_get_errors() {
        let s = server();
        assert_eq!(call(&s, json!({"jsonrpc":"2.0","id":1,"method":"nope"}))["error"]["code"], -32601);
        let r: Value = serde_json::from_str(&s.handle("{not json").unwrap()).unwrap();
        assert_eq!(r["error"]["code"], -32700);
        assert_eq!(call(&s, json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{}}))["error"]["code"], -32602);
        let r: Value = serde_json::from_str(&s.handle("[]").unwrap()).unwrap();
        assert_eq!(r["error"]["code"], -32600);
    }

    #[test]
    fn tools_list_and_call() {
        let s = server();
        let r = call(&s, json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}));
        let names: Vec<&str> = r["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"screenshot") && names.contains(&"step") && names.contains(&"read_memory"));
        let r = call(&s, json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"get_registers","arguments":{}}}));
        assert_eq!(r["result"]["isError"], false);
        // A tool failure is a result with isError, not a protocol error
        let r = call(&s, json!({"jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{"name":"read_memory","arguments":{"addr":0,"len":99999}}}));
        assert_eq!(r["result"]["isError"], true);
    }

    #[test]
    fn only_local_origins_and_hosts_are_accepted() {
        assert!(is_local("http://localhost:3000"));
        assert!(is_local("http://127.0.0.1"));
        assert!(is_local("127.0.0.1:8765"));
        assert!(is_local("http://[::1]:8765"));
        assert!(!is_local("https://evil.example"));
        assert!(!is_local("http://127.0.0.1.evil.example"));
        assert!(!is_local("http://localhost.evil.example:80"));
        assert!(!is_local("null"));
    }


    /// Send one raw HTTP request to a running server and return the whole reply
    fn http(addr: SocketAddr, request: &str) -> String {
        use std::io::Write;
        let mut s = std::net::TcpStream::connect(addr).unwrap();
        s.write_all(request.as_bytes()).unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out
    }

    #[test]
    fn serves_over_a_real_socket() {
        let bus = Arc::new(Mutex::new(Bus::new()));
        let control = Arc::new(Control::default());
        let addr = start(0, bus.clone(), control.clone()).unwrap();
        let post = |extra: &str, body: &str| {
            http(addr, &format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                addr.port(), extra, body.len(), body))
        };
        let r = post("", r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"set_registers","arguments":{"registers":{"pc":"0x8000"}}}}"#);
        assert!(r.starts_with("HTTP/1.1 200"), "{}", r);
        assert!(r.contains("\"isError\":false"), "{}", r);
        // The tool changed the machine that the front end holds
        assert_eq!(bus.lock().unwrap().cpu.regs.pc, 0x8000);
        let r = post("", r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"pause","arguments":{}}}"#);
        assert!(r.starts_with("HTTP/1.1 200"), "{}", r);
        assert!(control.paused.load(std::sync::atomic::Ordering::SeqCst));
        let r = post("Origin: https://evil.example\r\n", r#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#);
        assert!(r.starts_with("HTTP/1.1 403"), "{}", r);
        let r = post("", r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        assert!(r.starts_with("HTTP/1.1 202"), "{}", r);
    }
    #[test]
    fn routing() {
        let s = server();
        let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        let h = Some("127.0.0.1:8765");
        assert_eq!(route(&s, "POST", "/mcp", None, h, ping).0, 200);
        assert_eq!(route(&s, "POST", "/other", None, h, ping).0, 404);
        assert_eq!(route(&s, "GET", "/mcp", None, h, "").0, 405);
        assert_eq!(route(&s, "POST", "/mcp", Some("https://evil.example"), h, ping).0, 403);
        assert_eq!(route(&s, "POST", "/mcp", None, Some("evil.example"), ping).0, 403);
        assert_eq!(route(&s, "POST", "/mcp", None, h, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).0, 202);
    }
}
