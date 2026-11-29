//! A tiny Streamable HTTP MCP server for tests: `initialize` answers as JSON and opens a
//! session, `tools/list` answers as an event stream and only within that session.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;

use serde_json::{json, Value};

const SESSION: &str = "s-1";

/// Starts the server for `requests` connections; returns its URL.
pub fn start(requests: usize) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming().take(requests).flatten() {
            answer(stream);
        }
    });
    url
}

fn answer(mut stream: TcpStream) {
    let (headers, body) = read_request(&stream);
    let message: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    let id = message["id"].clone();
    let response = match message["method"].as_str().unwrap_or("") {
        "initialize" => reply(
            "application/json",
            &format!("Mcp-Session-Id: {SESSION}\r\n"),
            &json!({ "jsonrpc": "2.0", "id": id, "result": {} }).to_string(),
        ),
        "tools/list" if headers.contains(&format!("mcp-session-id: {SESSION}")) => {
            let result = json!({ "jsonrpc": "2.0", "id": id, "result": {
                "tools": [{ "name": "echo", "description": "Echoes" }]
            } });
            let events = format!("event: message\ndata: {result}\n\n");
            reply("text/event-stream", "", &events)
        }
        "tools/list" => "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n".to_string(),
        _ => "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\n\r\n".to_string(),
    };
    let _ = stream.write_all(response.as_bytes());
}

fn reply(kind: &str, extra: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\n{extra}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// The request's headers, lowercased, and its body.
fn read_request(stream: &TcpStream) -> (String, String) {
    let mut reader = BufReader::new(stream);
    let mut headers = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        headers.push_str(&line.to_lowercase());
    }
    let length = headers
        .lines()
        .find_map(|l| l.strip_prefix("content-length:"))
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    let _ = reader.read_exact(&mut body);
    (headers, String::from_utf8_lossy(&body).into_owned())
}
