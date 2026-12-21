//! The local bridge (idea from Hover, MIT): trusted MCP clients on this PC (Claude Code, Codex,
//! Claude Desktop, VS Code) can ask Tandem to do something on the desktop, check what it is doing,
//! run a web search, and stop it.
//!
//! It listens on 127.0.0.1 only, with a fresh secret each time it is started from the Connections
//! page, written to %APPDATA%\Tandem\bridge.json for "Tandem.exe mcp" (the small program a client
//! starts, see `stdio`). Every desktop request a client sends is shown to you on the review card and
//! runs only after you press Approve, in Safety and YOLO mode alike: Tandem never acts on a client's
//! say-so. Browsers can't reach it (anything with an Origin header is refused), and nothing a client
//! sends is saved as one of your rules.
use crate::state::Shared;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::AppHandle;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static PORT: AtomicU16 = AtomicU16::new(0);
static GEN: AtomicU64 = AtomicU64::new(0);
static TOKEN: Mutex<String> = Mutex::new(String::new());
/// (desktop requests allowed, web search allowed)
static ACCESS: Mutex<(bool, bool)> = Mutex::new((true, false));

fn file() -> std::path::PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    std::path::Path::new(&base).join("Tandem").join("bridge.json")
}

fn access() -> (bool, bool) {
    ACCESS.lock().map(|a| *a).unwrap_or((false, false))
}

pub fn status() -> Value {
    let (desktop, research) = access();
    json!({
        "active": ACTIVE.load(Ordering::SeqCst),
        "port": PORT.load(Ordering::SeqCst),
        "access": { "desktop": desktop, "research": research },
    })
}

/// The Connections page's switch: {enabled, access: {desktop, research}}.
pub fn set(app: &AppHandle, shared: &Arc<Shared>, data: &Value) -> Result<Value, String> {
    if let Some(on) = data["enabled"].as_bool() {
        let active = ACTIVE.load(Ordering::SeqCst);
        if !active {
            if let Some(a) = data.get("access") {
                if let Ok(mut g) = ACCESS.lock() {
                    *g = (a["desktop"].as_bool().unwrap_or(true), a["research"].as_bool().unwrap_or(false));
                }
            }
        }
        if on && !active {
            start(app.clone(), shared.clone())?;
        } else if !on && active {
            stop();
        }
    }
    Ok(status())
}

/// A secret no other program can guess: two hashes seeded by Windows' own randomness, the time and
/// this process.
fn new_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for k in 0..2u64 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(k);
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        h.write_u32(std::process::id());
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

fn start(app: AppHandle, shared: Arc<Shared>) -> Result<(), String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("the bridge couldn't start: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let token = new_token();
    let f = file();
    if let Some(dir) = f.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(&f, json!({ "port": port, "token": token }).to_string()).map_err(|e| format!("the bridge couldn't save its address: {e}"))?;
    if let Ok(mut t) = TOKEN.lock() {
        *t = token;
    }
    PORT.store(port, Ordering::SeqCst);
    ACTIVE.store(true, Ordering::SeqCst);
    let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = listener.set_nonblocking(true);
    crate::live::note(&format!("local bridge listening on 127.0.0.1:{port}"));
    std::thread::spawn(move || loop {
        if GEN.load(Ordering::SeqCst) != gen || !ACTIVE.load(Ordering::SeqCst) {
            break;
        }
        match listener.accept() {
            Ok((stream, _)) => {
                let (app, shared) = (app.clone(), shared.clone());
                std::thread::spawn(move || {
                    let _ = serve(stream, &app, &shared);
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(80)),
            Err(_) => std::thread::sleep(Duration::from_millis(300)),
        }
    });
    Ok(())
}

pub fn stop() {
    ACTIVE.store(false, Ordering::SeqCst);
    GEN.fetch_add(1, Ordering::SeqCst);
    PORT.store(0, Ordering::SeqCst);
    if let Ok(mut t) = TOKEN.lock() {
        t.clear();
    }
    let _ = std::fs::remove_file(file());
    crate::live::note("local bridge closed");
}

fn reply(stream: &mut TcpStream, code: u16, body: &str) -> std::io::Result<()> {
    let text = match code {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Error",
    };
    let head = format!("HTTP/1.1 {code} {text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()
}

fn serve(mut stream: TcpStream, app: &AppHandle, shared: &Arc<Shared>) -> std::io::Result<()> {
    let _ = stream.set_nonblocking(false);
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let (mut len, mut auth, mut origin, mut host) = (0usize, String::new(), false, String::new());
    for _ in 0..64 {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 || h == "\r\n" || h == "\n" {
            break;
        }
        let Some((k, v)) = h.split_once(':') else { continue };
        let v = v.trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "content-length" => len = v.parse().unwrap_or(0),
            "authorization" => auth = v.to_string(),
            "origin" => origin = true,
            "host" => host = v.to_string(),
            _ => {}
        }
    }
    if origin || !(host.starts_with("127.0.0.1:") || host.starts_with("localhost:")) {
        return reply(&mut stream, 403, r#"{"error":"forbidden"}"#);
    }
    let token = TOKEN.lock().map(|t| t.clone()).unwrap_or_default();
    if token.is_empty() || auth != format!("Bearer {token}") {
        return reply(&mut stream, 401, r#"{"error":"not allowed"}"#);
    }
    if method != "POST" || path != "/mcp" || len == 0 || len > 64 * 1024 {
        return reply(&mut stream, 400, r#"{"error":"bad request"}"#);
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    let Ok(v) = serde_json::from_slice::<Value>(&body) else {
        return reply(&mut stream, 200, &fail(Value::Null, -32700, "Invalid JSON").to_string());
    };
    // Long jobs: the client waits for the answer.
    stream.set_read_timeout(None)?;
    match rpc(app, shared, &v) {
        Some(out) => reply(&mut stream, 200, &out.to_string()),
        None => reply(&mut stream, 202, ""),
    }
}

fn fail(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn text_result(id: Value, text: &str, error: bool) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": { "content": [{ "type": "text", "text": text }], "isError": error } })
}

fn tools() -> Vec<Value> {
    let (desktop, research) = access();
    let mut t = vec![
        json!({ "name": "status", "description": "What Tandem is doing right now on this PC.", "inputSchema": { "type": "object", "properties": {} } }),
        json!({ "name": "stop", "description": "Stop everything Tandem is doing.", "inputSchema": { "type": "object", "properties": {} } }),
    ];
    if desktop {
        t.push(json!({
            "name": "do_on_desktop",
            "description": "Ask Tandem to do something on this Windows PC (open apps, click, type, browse). The person sees the request and must approve it before anything happens. Answers with what Tandem did.",
            "inputSchema": { "type": "object", "properties": { "request": { "type": "string", "description": "What to do, in plain words." } }, "required": ["request"] }
        }));
    }
    if research {
        t.push(json!({
            "name": "web_search",
            "description": "Search the public web through Tandem's server. Answers with up to ten results (title, snippet, address).",
            "inputSchema": { "type": "object", "properties": { "query": { "type": "string" } }, "required": ["query"] }
        }));
    }
    t
}

fn rpc(app: &AppHandle, shared: &Arc<Shared>, v: &Value) -> Option<Value> {
    let id = v["id"].clone();
    let method = v["method"].as_str().unwrap_or("");
    if v.get("id").is_none() {
        return None; // a notification
    }
    Some(match method {
        "initialize" => json!({
            "jsonrpc": "2.0", "id": id,
            "result": {
                "protocolVersion": v["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "tandem", "version": env!("CARGO_PKG_VERSION") }
            }
        }),
        "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        "tools/list" => json!({ "jsonrpc": "2.0", "id": id, "result": { "tools": tools() } }),
        "tools/call" => call(app, shared, id, &v["params"]),
        _ => fail(id, -32601, "Method not found"),
    })
}

fn call(app: &AppHandle, shared: &Arc<Shared>, id: Value, params: &Value) -> Value {
    let (desktop, research) = access();
    let args = &params["arguments"];
    match params["name"].as_str().unwrap_or("") {
        "status" => {
            let busy = shared.busy.load(Ordering::SeqCst);
            text_result(id, if busy { "Tandem is working on a request right now." } else { "Tandem is idle." }, false)
        }
        "stop" => {
            crate::flow::stop_all(app, shared);
            crate::hover::halt(app);
            text_result(id, "Stopped everything Tandem was doing.", false)
        }
        "do_on_desktop" if desktop => {
            let request: String = args["request"].as_str().unwrap_or("").trim().chars().take(500).collect();
            if request.is_empty() {
                return text_result(id, "Say what to do in \"request\".", true);
            }
            if shared.busy.load(Ordering::SeqCst) {
                return text_result(id, "Tandem is busy with another request. Try again when it is idle.", true);
            }
            crate::live::note(&format!("MCP client asks: {request}"));
            if !crate::hover::approve_client(app, shared, &request) {
                return text_result(id, "The person didn't approve this request, so nothing was done.", true);
            }
            let (state, msg) = crate::flow::job_text_outcome(app, shared, request);
            text_result(id, &format!("{state}: {msg}"), state != "done")
        }
        "web_search" if research => {
            let query: String = args["query"].as_str().unwrap_or("").trim().chars().take(300).collect();
            if query.is_empty() {
                return text_result(id, "Give a \"query\".", true);
            }
            match crate::brain::collect(&shared.cfg, &json!({ "query": query, "mode": "search", "limit": 5 })) {
                Ok(v) => {
                    let rows: Vec<String> = v["rows"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .take(10)
                                .map(|r| format!("- {}: {} ({})", r["title"].as_str().unwrap_or(""), r["snippet"].as_str().unwrap_or(""), r["source"].as_str().unwrap_or("")))
                                .collect()
                        })
                        .unwrap_or_default();
                    text_result(id, &if rows.is_empty() { "No results.".to_string() } else { rows.join("\n") }, false)
                }
                Err(e) => text_result(id, &format!("The search failed: {e}"), true),
            }
        }
        other => text_result(id, &format!("{other} isn't available. Check the Local bridge switches on Tandem's Connections page."), true),
    }
}

/// "Tandem.exe mcp": the small program an MCP client starts. It passes each line the client writes
/// to the running Tandem's bridge and writes back the answer. Tandem must be running with the bridge
/// started on its Connections page.
pub fn stdio() {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    let client = reqwest::blocking::Client::builder().no_proxy().timeout(Duration::from_secs(900)).build().ok();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let v: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => {
                let _ = writeln!(out, "{}", fail(Value::Null, -32700, "Invalid JSON"));
                let _ = out.flush();
                continue;
            }
        };
        let wants_reply = v.get("id").is_some();
        // Read each time: the bridge gets a new address and secret whenever it is started again.
        let descriptor = std::fs::read(file()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        let answer = match (&descriptor, &client) {
            (Some(d), Some(c)) => {
                let port = d["port"].as_u64().unwrap_or(0);
                let token = d["token"].as_str().unwrap_or("");
                c.post(format!("http://127.0.0.1:{port}/mcp"))
                    .bearer_auth(token)
                    .json(&v)
                    .send()
                    .ok()
                    .and_then(|r| if r.status().as_u16() == 202 { None } else { r.json::<Value>().ok() })
            }
            _ => None,
        };
        if wants_reply {
            let a = answer.unwrap_or_else(|| fail(v["id"].clone(), -32000, "Tandem's local bridge isn't running. Open Tandem, go to Connections and press Start bridge."));
            let _ = writeln!(out, "{a}");
            let _ = out.flush();
        }
    }
}
