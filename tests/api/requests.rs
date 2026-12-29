//! Who may ask, and how.
use super::*;

#[test]
fn only_get_works() {
    let w = World::new();
    let height = w.json("/status")["height"].clone();
    for method in ["POST", "PUT", "DELETE", "PATCH", "HEAD", "OPTIONS", "get", "CONNECT"] {
        let (code, _) = split(&w.raw(format!("{method} /status HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes()));
        assert_eq!(code, 405, "{method}");
    }
    assert_eq!(w.json("/status")["height"], height);
    assert_eq!(w.chain.lock().unwrap().pool_len(), 0);
}

#[test]
fn oversized_and_malformed_requests_are_refused() {
    let w = World::new();
    let long = format!("GET /status HTTP/1.1\r\nHost: localhost\r\nX: {}\r\n\r\n", "a".repeat(MAX_REQUEST));
    assert_eq!(split(&w.raw(long.as_bytes())).0, 431);
    // Even when it never ends.
    assert_eq!(split(&w.raw(&vec![b'a'; MAX_REQUEST * 4])).0, 431);
    for bad in [
        "\r\n\r\n",
        "GET /status\r\n\r\n",
        "GET /status HTTP/2\r\nHost: localhost\r\n\r\n",
        "GET  /status HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "GET status HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "GET http://localhost/status HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "GET /status HTTP/1.1\r\nHost: localhost\r\nHost: localhost\r\n\r\n",
        "GET /status HTTP/1.1\r\nHost: localhost\r\nno colon\r\n\r\n",
        "GET /status HTTP/1.1\r\nHost: localhost\r\nContent-Length: 5\r\n\r\nhello",
        "GET /status HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n",
        "GET /status HTTP/1.1\r\nHost: localhost\r\nOrigin: http://localhost\nX: y\r\n\r\n",
    ] {
        assert_eq!(split(&w.raw(bad.as_bytes())).0, 400, "{bad:?}");
    }
    assert_eq!(split(&w.raw(b"GET /\xff\xfe HTTP/1.1\r\nHost: localhost\r\n\r\n")).0, 400);
    for bad in ["/blocks?limit=-1", "/blocks?limit=x", "/blocks?limit=", "/blocks?limit=+5", "/blocks?what=1", "/blocks/abc", "/status?a=1"]
    {
        assert_eq!(w.get(bad).0, 400, "{bad}");
    }
    let past_u64 = format!("/blocks?limit={}0", u64::MAX);
    assert_eq!(w.get(&past_u64).0, 400);
    for gone in ["/", "/nope", "/status/", "/blocks/99", "/blocks/0", "/players/nobody", "/players/", "/players/%00", "/../wallet.key"] {
        assert_eq!(w.get(gone).0, 404, "{gone}");
    }
    assert_eq!(w.get("/status").0, 200, "still answering");
}

#[test]
fn other_websites_cannot_read_a_private_node() {
    let w = World::new();
    let ask = |host: &str, origin: &str| w.raw(format!("GET /status HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\n\r\n").as_bytes());
    for origin in ["http://localhost:8000", "http://127.0.0.1:8000", "http://[::1]:8000"] {
        assert!(ask("127.0.0.1:1", origin).contains(&format!("Access-Control-Allow-Origin: {origin}\r\n")), "{origin}");
    }
    for origin in ["https://evil.example", "http://localhost.evil.example", "http://127.0.0.1.evil.example", "null"] {
        let a = ask("127.0.0.1:1", origin);
        assert!(split(&a).0 == 200 && !a.contains("Allow-Origin"), "{origin}");
    }
    // A website that points its own name at this machine.
    assert_eq!(split(&ask("evil.example", "http://evil.example")).0, 403);
    assert_eq!(split(&w.raw(b"GET /status HTTP/1.1\r\n\r\n")).0, 403);
}

#[test]
fn slow_visitors_are_dropped() {
    let w = World::new();
    let idle: Vec<TcpStream> = (0..MAX_VISITORS)
        .map(|_| {
            let mut s = TcpStream::connect(w.at).unwrap();
            s.write_all(b"GET /status").unwrap();
            s
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    // Every seat is taken, so this waits until the first idle one is thrown out.
    let t = Instant::now();
    assert_eq!(w.get("/status").0, 200);
    let waited = t.elapsed();
    assert!(waited > Duration::from_secs(3) && waited < Duration::from_secs(8), "waited {waited:?}");
    drop(idle);
}

#[test]
fn an_address_without_an_ip_stays_on_this_machine() {
    assert_eq!(api::parse_address("26680").unwrap().to_string(), "127.0.0.1:26680");
    assert_eq!(api::parse_address("0.0.0.0:26680").unwrap().to_string(), "0.0.0.0:26680");
    assert!(api::parse_address("everywhere").is_err());
}
