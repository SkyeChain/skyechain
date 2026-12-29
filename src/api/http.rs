//! The little of HTTP the explorer needs: one bounded GET, one JSON answer.
use std::io::{Read as _, Write as _};
use std::net::{IpAddr, Shutdown, TcpStream};
use std::time::Duration;

use eyre::Result;
use serde_json::Value;

use super::{problem, route, Refusal, View, MAX_REQUEST};
use crate::join::Timed;

pub(super) fn visit(s: &mut Timed, ours: bool, view: &impl Fn() -> Result<View>) -> std::io::Result<()> {
    let mut head = Vec::with_capacity(1024);
    let mut buf = [0; 1024];
    let end = loop {
        let n = s.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        head.extend_from_slice(&buf[..n]);
        if let Some(end) = head.windows(4).position(|w| w == b"\r\n\r\n").filter(|end| *end <= MAX_REQUEST) {
            break end;
        }
        if head.len() > MAX_REQUEST {
            answer(s, 431, &problem("request is too large"), None)?;
            return hang_up(&s.0);
        }
    };
    let (code, body, origin) = match parse(&head[..end], ours) {
        Err((code, why)) => (code, problem(why), None),
        Ok(r) => {
            let (code, body) = match view() {
                Ok(v) => route(&v, r.path, r.query).unwrap_or_else(|(code, why)| (code, problem(why))),
                Err(_) => (500, problem("cannot read the ledger")),
            };
            (code, body, r.origin)
        }
    };
    answer(s, code, &body, origin)?;
    hang_up(&s.0)
}

/// Closing with unread input would reset the connection and lose the answer.
fn hang_up(mut s: &TcpStream) -> std::io::Result<()> {
    s.shutdown(Shutdown::Write)?;
    s.set_read_timeout(Some(Duration::from_millis(200)))?;
    let mut buf = [0; 4096];
    for _ in 0..16 {
        if s.read(&mut buf)? == 0 {
            break;
        }
    }
    Ok(())
}

fn answer(s: &mut Timed, code: u16, body: &Value, origin: Option<&str>) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed\r\nAllow: GET",
        431 => "Request Header Fields Too Large",
        _ => "Internal Server Error",
    };
    let cors = origin.map_or(String::new(), |o| format!("Access-Control-Allow-Origin: {o}\r\n"));
    let body = body.to_string();
    let len = body.len();
    let head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {len}\r\n{cors}Vary: Origin\r\n\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n"
    );
    s.write_all((head + &body).as_bytes())
}

struct Request<'a> {
    path: &'a str,
    query: &'a str,
    /// The website that may read the answer.
    origin: Option<&'a str>,
}

/// Is this `HOST` or `HOST:PORT` on this machine?
fn is_here(host: &str) -> bool {
    let name = match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    };
    name == "localhost" || name.trim_matches(['[', ']']).parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn parse(head: &[u8], ours: bool) -> Result<Request<'_>, Refusal> {
    let bad = (400, "that is not a request this node understands");
    let text = std::str::from_utf8(head).map_err(|_| bad)?;
    let mut lines = text.split("\r\n");
    let first: Vec<&str> = lines.next().ok_or(bad)?.split(' ').collect();
    let [method, target, "HTTP/1.1" | "HTTP/1.0"] = first[..] else { return Err(bad) };
    if method != "GET" {
        return Err((405, "this node can only be read"));
    }
    if !target.starts_with('/') || !target.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(bad);
    }
    let (mut host, mut origin) = (None, None);
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(bad)?;
        let (name, value) = (name.to_ascii_lowercase(), value.trim());
        if value.bytes().any(|b| b.is_ascii_control() && b != b'\t') {
            return Err(bad);
        }
        match name.as_str() {
            "host" if host.replace(value).is_some() => return Err(bad),
            "origin" if origin.replace(value).is_some() => return Err(bad),
            "content-length" if value != "0" => return Err((400, "send no body")),
            "transfer-encoding" => return Err((400, "send no body")),
            _ => {}
        }
    }
    // A node only its owner can reach must not be readable by the websites that owner visits, even
    // ones that point their own name at this machine.
    if ours {
        if !host.is_some_and(is_here) {
            return Err((403, "this node only answers its own machine"));
        }
        origin = origin.filter(|o| o.split_once("://").is_some_and(|(_, h)| is_here(h)));
    } else {
        origin = origin.map(|_| "*");
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    Ok(Request { path, query, origin })
}
