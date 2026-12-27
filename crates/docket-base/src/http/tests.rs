use super::*;
use crate::secret::static_token;
use std::sync::atomic::{AtomicUsize, Ordering};

const TOKEN: &str = "canary-token-0123456789";

fn client(address: &str, sign: Sign, transport: Option<Arc<dyn Transport>>) -> Client {
    Client::new(Config { service: "s".into(), address: address.into(), token: Some(static_token(TOKEN)), sign, transport, ..Config::default() }).unwrap()
}

fn get(path: &str) -> Request {
    Request { tried: "read it".into(), method: "GET", path: path.into(), ..Request::default() }
}

fn post(path: &str) -> Request {
    Request { method: "POST", write: true, body: Body::Json(json::map([("a", "<ü>".into())])), ..get(path) }
}

#[test]
fn only_https_or_this_computer() {
    for address in ["https://a.example", "http://localhost:80", "http://127.0.0.1", "http://[::1]:1"] {
        assert!(Client::new(Config { address: address.into(), ..Config::default() }).is_ok(), "{address}");
    }
    for address in ["http://a.example", "http://10.0.0.1", "https://me@a.example", "ftp://a.example", "a.example", "", "https://"] {
        let c = Client::new(Config { address: address.into(), ..Config::default() });
        assert_eq!(c.err().and_then(|e| e.code()), Some(Code::InvalidInput), "{address}");
    }
}

#[test]
fn the_token_is_in_the_header_and_nowhere_else() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let note = seen.clone();
    let server = serve(Arc::new(move |r: &Wire| {
        note.lock().unwrap().push(r.clone());
        let auth = r.headers.get("Authorization").to_string();
        Response { status: 418, headers: Headers(vec![("X-Echo".into(), auth.clone())]), body: auth.into_bytes() }
    }));
    let basic = format!("Basic {}", hash::to_base64(format!("ana:{TOKEN}").as_bytes()));
    for (sign, want) in [(Sign::Bearer, format!("Bearer {TOKEN}")), (Sign::Plain, TOKEN.into()), (Sign::Basic("ana".into()), basic)] {
        let out = client(&(server.url.clone() + "/base/"), sign, None).call(&Ctx::background(), &post("/x%2Fy")).unwrap();
        let r = seen.lock().unwrap().pop().unwrap();
        assert_eq!((r.path.as_str(), r.headers.get("authorization"), r.headers.get("accept")), ("/base/x%2Fy", want.as_str(), "application/json"));
        assert_eq!(r.body, "{\"a\":\"\\u003cü\\u003e\"}".as_bytes());
        let text = out.headers.get("x-echo").to_string() + &String::from_utf8_lossy(&out.body);
        assert!(out.status == 418 && text.contains("[secret]"), "{text}");
        assert!(!text.contains(TOKEN) && !text.contains(want.split(' ').next_back().unwrap()), "{text}");
    }
}

#[test]
fn a_redirect_stays_on_the_server() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let server = serve(Arc::new(move |r: &Wire| {
        count.fetch_add(1, Ordering::SeqCst);
        match r.path.as_str() {
            "/a" => Response::status(302).with("Location", "/b?x=1"),
            "/b" => Response::of(200, &r.query.as_str().into()),
            "/loop" => Response::status(302).with("Location", "/loop"),
            _ => Response::status(302).with("Location", "http://127.0.0.1:1/"),
        }
    }));
    let (ctx, c) = (Ctx::background(), client(&server.url, Sign::Bearer, None));
    assert_eq!(c.call(&ctx, &get("/a")).unwrap().body, b"\"x=1\"\n");
    for r in [get("/loop"), get("/away"), post("/a")] {
        assert_eq!(c.call(&ctx, &r).unwrap_err().code(), Some(Code::ServiceRefused));
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2 + 6 + 1 + 1);
}

#[test]
fn a_lost_answer() {
    let (ctx, handler) = (Ctx::background(), Arc::new(|_: &Wire| Response::status(200)));
    let lose = LoseAnswers::new(Arc::new(Fake(handler)), |_| true);
    lose.start();
    let c = client("https://a.example", Sign::Bearer, Some(lose));
    assert_eq!(c.call(&ctx, &get("/")).unwrap_err().code(), Some(Code::Network));
    assert_eq!(c.call(&ctx, &post("/")).unwrap_err().code(), Some(Code::OutcomeUnknown));
    // Nothing listens there, so nothing was sent.
    let c = client("http://127.0.0.1:1", Sign::Bearer, None);
    let e = c.call(&ctx, &post("/")).unwrap_err();
    assert_eq!(e.to_string(), "network: read it: the connection failed: connection refused");
    // This one takes the request and closes.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let c = client(&format!("http://{}", listener.local_addr().unwrap()), Sign::Bearer, None);
    std::thread::spawn(move || {
        for s in listener.incoming() {
            let _ = std::io::Read::read(&mut s.unwrap(), &mut [0; 4096]);
        }
    });
    assert_eq!(c.call(&ctx, &post("/")).unwrap_err().code(), Some(Code::OutcomeUnknown));
}

#[test]
fn the_end_of_the_context_stops_the_wait() {
    let server = serve(Arc::new(|_: &Wire| {
        std::thread::sleep(Duration::from_secs(3));
        Response::status(200)
    }));
    let start = Instant::now();
    let c = client(&server.url, Sign::Bearer, None);
    let e = c.call(&Ctx::background().with_timeout(Duration::from_millis(150)), &post("/")).unwrap_err();
    assert!(e.code() == Some(Code::OutcomeUnknown) && e.cause().ends_with("no answer in time"), "{e}");
    let ctx = Ctx::background().with_cancel();
    let other = ctx.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        other.cancel();
    });
    let e = c.call(&ctx, &get("/")).unwrap_err();
    assert!(e.code() == Some(Code::Network) && e.cause() == "context canceled", "{e}");
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn a_short_token_and_a_large_answer() {
    let ctx = Ctx::background();
    let short = Client::new(Config { address: "https://a.example".into(), token: Some(static_token("abc")), ..Config::default() }).unwrap();
    assert_eq!(short.call(&ctx, &get("/")).unwrap_err().code(), Some(Code::InvalidInput));
    let server = serve(Arc::new(|_: &Wire| Response { status: 200, headers: Headers::default(), body: vec![b'x'; MAX_BODY + 1] }));
    let c = client(&server.url, Sign::Bearer, None);
    assert_eq!(c.call(&ctx, &get("/")).unwrap_err().code(), Some(Code::TooLarge));
    assert_eq!(c.call(&ctx, &post("/")).unwrap_err().code(), Some(Code::OutcomeUnknown));
}

#[test]
fn the_trace_shows_no_value() {
    let seen = Arc::new(Mutex::new(String::new()));
    let note = seen.clone();
    let c = Client::new(Config {
        address: "https://a.example".into(),
        token: Some(static_token(TOKEN)),
        trace: Some(Arc::new(move |t: &Trace| *note.lock().unwrap() += &format!("{t}\n{}\n", t.to_json().plain()))),
        transport: Some(Arc::new(Fake(Arc::new(|_: &Wire| Response::status(429).with("Retry-After", "12"))))),
        ..Config::default()
    })
    .unwrap();
    c.call(&Ctx::background(), &Request { query: url::values([("q", "private"), ("a", "private")]), ..get("/x") }).unwrap();
    let text = seen.lock().unwrap().clone();
    let want = "GET /x?a,q 429 0s retry=after_wait wait=12s\n{\"method\":\"GET\",\"path\":\"/x\",\"query\":[\"a\",\"q\"],\"status\":429,\"took_ms\":0,";
    assert!(text.starts_with(want), "{text}");
    assert!(!text.contains("private") && !text.contains(TOKEN));
}

#[test]
fn a_trace_without_advice() {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = seen.clone();
    let trace: super::Tracer = Arc::new(move |t: &super::Trace| log.lock().unwrap().extend([t.to_json().plain(), t.without_advice().to_json().plain()]));
    let answer = |_: &Wire| Response::status(429).with("Retry-After", "7");
    let c = Client::new(Config { address: "https://a.example".into(), trace: Some(trace), transport: Some(Arc::new(super::Fake(Arc::new(answer)))), ..Config::default() }).unwrap();
    c.call(&Ctx::background(), &Request { tried: "x".into(), method: "GET", path: "/".into(), ..Request::default() }).unwrap();
    assert_eq!(
        *seen.lock().unwrap(),
        [r#"{"method":"GET","path":"/","status":429,"took_ms":0,"retry":"after_wait","retry_after_seconds":7}"#, r#"{"method":"GET","path":"/","status":429,"took_ms":0}"#]
    );
}

/// A source of a program that uses the library can give anything, and a line break would start a header of its own.
#[test]
fn a_token_with_a_line_break() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let handler = move |_: &Wire| {
        count.fetch_add(1, Ordering::SeqCst);
        Response::status(200)
    };
    for bad in ["canary-token\r\nX-Own: 1", "canary-token\n", "canary-token\u{85}"] {
        let source: TokenSource = Arc::new(move |_| Ok(Secret::new(bad)));
        let c = Client::new(Config { address: "https://a.example".into(), token: Some(source), transport: Some(Arc::new(Fake(Arc::new(handler.clone())))), ..Config::default() }).unwrap();
        let e = c.call(&Ctx::background(), &get("/")).unwrap_err();
        let r = e.refusal().unwrap();
        assert!(r.code == Code::InvalidInput && r.cause.contains("a line break or another control character") && !r.text().contains("canary"), "{e}");
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}
