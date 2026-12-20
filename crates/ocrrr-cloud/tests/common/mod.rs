//! A tiny scripted HTTP server on a `TcpListener` thread for provider tests.
#![allow(dead_code)]

use serde_json::Value;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

#[derive(Debug, Clone)]
pub struct Req {
    pub method: String,
    /// Path including the query string.
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Req {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == &name.to_lowercase())
            .map(|(_, v)| v.as_str())
    }
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|e| panic!("body is not JSON ({e}): {}", self.body))
    }
}

#[derive(Debug, Clone)]
pub struct Reply {
    pub status: u16,
    pub content_type: &'static str,
    pub body: String,
}

pub fn json_reply(status: u16, body: &str) -> Reply {
    Reply {
        status,
        content_type: "application/json",
        body: body.to_string(),
    }
}

pub fn sse_reply(events: &[&str]) -> Reply {
    let mut body = String::new();
    for e in events {
        body.push_str(&format!("data: {e}\n\n"));
    }
    Reply {
        status: 200,
        content_type: "text/event-stream",
        body,
    }
}

pub struct Mock {
    pub base: String,
    reqs: Arc<Mutex<Vec<Req>>>,
    handle: Option<JoinHandle<()>>,
}

impl Mock {
    /// Serve exactly `replies.len()` connections, in order.
    pub fn start(replies: Vec<Reply>) -> Mock {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let reqs = Arc::new(Mutex::new(Vec::new()));
        let reqs2 = reqs.clone();
        let handle = std::thread::spawn(move || {
            for reply in replies {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let req = read_request(&mut stream);
                reqs2.lock().unwrap().push(req);
                let reason = match reply.status {
                    200 => "OK",
                    400 => "Bad Request",
                    401 => "Unauthorized",
                    429 => "Too Many Requests",
                    500 => "Internal Server Error",
                    _ => "Status",
                };
                let head = format!(
                    "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    reply.status,
                    reason,
                    reply.content_type,
                    reply.body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(reply.body.as_bytes());
                let _ = stream.flush();
            }
        });
        Mock {
            base,
            reqs,
            handle: Some(handle),
        }
    }

    /// Wait for all scripted replies to be served and return the captured requests.
    pub fn finish(mut self) -> Vec<Req> {
        if let Some(h) = self.handle.take() {
            h.join().unwrap();
        }
        let r = self.reqs.lock().unwrap().clone();
        r
    }
}

fn read_request(stream: &mut TcpStream) -> Req {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    let header_end = loop {
        let n = stream.read(&mut tmp).unwrap();
        assert!(n > 0, "connection closed before headers");
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap();
    let mut it = first.split(' ');
    let method = it.next().unwrap().to_string();
    let path = it.next().unwrap().to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
        .collect();
    let chunked = headers
        .iter()
        .any(|(k, v)| k == "transfer-encoding" && v.contains("chunked"));
    let len: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    let mut body = buf[header_end..].to_vec();
    if chunked {
        // Decode chunked transfer encoding.
        let mut decoded = Vec::new();
        let mut raw = body;
        loop {
            while !raw.windows(2).any(|w| w == b"\r\n") {
                let n = stream.read(&mut tmp).unwrap();
                raw.extend_from_slice(&tmp[..n]);
            }
            let pos = raw.windows(2).position(|w| w == b"\r\n").unwrap();
            let size =
                usize::from_str_radix(String::from_utf8_lossy(&raw[..pos]).trim(), 16).unwrap();
            raw.drain(..pos + 2);
            if size == 0 {
                break;
            }
            while raw.len() < size + 2 {
                let n = stream.read(&mut tmp).unwrap();
                raw.extend_from_slice(&tmp[..n]);
            }
            decoded.extend_from_slice(&raw[..size]);
            raw.drain(..size + 2);
        }
        body = decoded;
    } else {
        while body.len() < len {
            let n = stream.read(&mut tmp).unwrap();
            assert!(n > 0, "connection closed mid-body");
            body.extend_from_slice(&tmp[..n]);
        }
    }
    Req {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).to_string(),
    }
}
