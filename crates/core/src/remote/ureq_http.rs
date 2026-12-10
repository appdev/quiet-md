//! [`Http`] that keeps connections open (ureq over rustls), for cloud sync:
//! a sync is several small requests in a row, and a TLS handshake for each,
//! as [`CurlHttp`](super::CurlHttp) does, costs a second apiece far away.

use super::proxy::{self, Route, Source};
use super::{Error, Http, PAUSED, Request, Response, Result};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// `fixed`: the one proxy given (or none, `local`); None follows [`proxy::route`] at each
/// request, so a proxy found (or set, or started) after this was made is used. One agent
/// per way to connect, each keeping its connections; the way that last worked is tried first.
#[derive(Clone)]
pub struct UreqHttp { fixed: Option<Route>, local: bool, public_share: bool, agents: Arc<Mutex<HashMap<Option<String>, ureq::Agent>>>, good: Arc<Mutex<Option<Option<String>>>> }

/// The largest body read back: one object or batch is at most 32 MB.
const MAX_BODY: u64 = 40 * 1024 * 1024;

impl UreqHttp {
    /// `proxy`: that proxy alone (`http://host:port`, `socks5h://…`); None follows the
    /// environment, Settings › Sync and the system ([`proxy::route`]).
    pub fn new(proxy: Option<&str>) -> Self {
        let fixed = proxy.map(|p| Route { proxies: vec![proxy::url_of(p)], direct: false, bypass: String::new(), from: Source::Setting });
        UreqHttp { fixed, local: false, public_share: false, agents: Arc::default(), good: Arc::default() }
    }

    /// Plain `http://` allowed too, no proxy: a local `wrangler dev`.
    pub fn local() -> Self { UreqHttp { fixed: Some(Route::direct()), local: true, ..Self::new(None) } }

    /// Anonymous requests to a fixed share origin. Use the app's proxy, with
    /// redirects disabled and a shorter deadline than the sync connection.
    pub fn for_public_share() -> Self { Self { public_share: true, ..Self::new(None) } }

    pub fn send_limited(&self, req: Request, limit: u64) -> Result<Response> {
        self.send_maybe(req, &|_| {}, None, limit.min(MAX_BODY))
    }

    /// The way the last request that went through used: a proxy's URL, or None directly (`quiet sync check`).
    pub fn way(&self) -> Option<Option<String>> { self.good.lock().unwrap_or_else(|e| e.into_inner()).clone() }

    fn agent(&self, way: &Option<String>) -> std::result::Result<ureq::Agent, String> {
        let mut agents = self.agents.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(a) = agents.get(way) { return Ok(a.clone()) }
        let proxy = match way { Some(p) => Some(ureq::Proxy::new(p).map_err(|e| format!("{p}: {e}"))?), None => None };
        let agent: ureq::Agent = if self.local {
            ureq::Agent::config_builder().http_status_as_error(false).proxy(None).timeout_global(Some(Duration::from_secs(300))).build().into()
        } else {
            let config = ureq::Agent::config_builder()
                .http_status_as_error(false)
                .https_only(true)
                .proxy(proxy)
                // Through a local proxy that isn't there, refused at once; straight to a blocked host, this long.
                .timeout_connect(Some(Duration::from_secs(15)))
                // Kept between syncs (a pause of a few seconds) to skip a new TLS handshake, 1–2 s through a proxy; one a proxy dropped meanwhile is retried (`send`).
                .max_idle_age(Duration::from_secs(55))
                // Stalled, not slow: a link of 30 KB/s takes minutes over a 4 MB request and must still
                // get there (a 300 s limit on the whole request made a phone fetch the same pictures
                // again and again, stuck at 9%); one that moves nothing for a minute is given up.
                .timeout_per_read(Some(Duration::from_secs(60)))
                .timeout_per_write(Some(Duration::from_secs(60)))
                .timeout_global(Some(Duration::from_secs(3 * 3600)))
                .user_agent(concat!("Quiet/", env!("CARGO_PKG_VERSION")));
            let config = if self.public_share { config.max_redirects(0).timeout_global(Some(Duration::from_secs(120))) } else { config };
            config.build().into()
        };
        agents.insert(way.clone(), agent.clone());
        Ok(agent)
    }

    /// Each way of `route` in turn (the one that last worked first) while the connection
    /// can't be made; what each said, when none could, in the error.
    fn via(&self, route: &Route, req: &Request, sent: &dyn Fn(u64), stop: Option<&AtomicBool>, limit: u64) -> std::result::Result<Response, (Error, bool)> {
        let mut ways = route.ways();
        if let Some(g) = self.good.lock().unwrap_or_else(|e| e.into_inner()).clone() && let Some(i) = ways.iter().position(|w| *w == g) { let w = ways.remove(i); ways.insert(0, w) }
        let (n, mut said) = (ways.len(), vec![]);
        for way in ways {
            let agent = match self.agent(&way) { Ok(a) => a, Err(e) => { said.push(e); continue } };
            let stale = |r: &std::result::Result<Response, (Error, bool)>| matches!(r, Err((Error::Offline(m), _)) if m.contains("end of file") || m.contains("reset") || m.contains("broken pipe"));
            let mut r = once(&agent, req.clone(), sent, stop, limit);
            if self.public_share && req.method != "GET" && r.is_err() { return r; }
            for _ in 0..2 { if !stale(&r) { break } r = once(&agent, req.clone(), sent, stop, limit) }
            match r {
                Ok(x) => { *self.good.lock().unwrap_or_else(|e| e.into_inner()) = Some(way); return Ok(x) }
                Err((Error::Offline(m), true)) => said.push(match &way { Some(p) => format!("{p}: {m}"), None if n > 1 => format!("direct: {m}"), None => m }),
                // What the ways before said still goes with it.
                Err((Error::Offline(m), c)) if !said.is_empty() => { said.push(match &way { Some(p) => format!("{p}: {m}"), None => format!("direct: {m}") }); return Err((Error::Offline(said.join("; ")), c)) }
                Err(e) => return Err(e),
            }
        }
        Err((Error::Offline(said.join("; ")), true))
    }
}

impl Http for UreqHttp {
    /// A kept-open connection the server has since closed fails at once:
    /// tried again once on a fresh one. Safe for this API: object uploads
    /// are idempotent and a repeated head move is refused as moved.
    fn send(&self, req: Request) -> Result<Response> { self.send_counted(req, &|_| {}) }

    /// When no way could connect, the proxy settings are looked at again (a proxy client
    /// started, stopped or switched mode since) and, if they changed, tried once more.
    /// An error says which host couldn't be reached (`oauth2.googleapis.com: …`).
    fn send_counted(&self, req: Request, sent: &dyn Fn(u64)) -> Result<Response> { self.send_maybe(req, sent, None, MAX_BODY) }

    /// On a thread of its own, so a pause answers at once: bytes already handed to the system
    /// (a slow link drains them for many seconds) are no reason to wait. The request left behind
    /// stops at its next read or write; one that lands all the same is found by the next sync.
    fn send_until(&self, req: Request, sent: &dyn Fn(u64), stop: &Arc<AtomicBool>) -> Result<Response> {
        if stop.load(Ordering::SeqCst) { return Err(Error::Offline(PAUSED.into())) }
        let (me, flag) = (self.clone(), stop.clone());
        let (done_tx, done) = std::sync::mpsc::channel();
        let (went_tx, went) = std::sync::mpsc::channel::<u64>();
        std::thread::Builder::new().name("cloud-request".into()).spawn(move || {
            let r = me.send_maybe(req, &|n| { let _ = went_tx.send(n); }, Some(&*flag), MAX_BODY);
            let _ = done_tx.send(r);
        }).map_err(|e| Error::Other(e.to_string()))?;
        loop {
            let r = done.recv_timeout(std::time::Duration::from_millis(50));
            for n in went.try_iter() { sent(n) }
            match r {
                Ok(r) => return r,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if stop.load(Ordering::SeqCst) => return Err(Error::Offline(PAUSED.into())),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Err(Error::Other("a request thread stopped".into())),
            }
        }
    }
}

impl UreqHttp {
    fn send_maybe(&self, req: Request, sent: &dyn Fn(u64), stop: Option<&AtomicBool>, limit: u64) -> Result<Response> {
        let (method, path) = (req.method.clone(), req.url.split_once("://").and_then(|(_, r)| r.find('/').map(|i| r[i..].to_string())).unwrap_or_default());
        let host = req.url.split_once("://").map_or("", |(_, r)| r.split(['/', '?']).next().unwrap_or(r)).to_string();
        let t = web_time::Instant::now();
        let route = self.fixed.clone().unwrap_or_else(proxy::route);
        let mut r = self.via(&route, &req, sent, stop, limit);
        if (!self.public_share || req.method == "GET") && self.fixed.is_none() && !stop.is_some_and(|s| s.load(Ordering::SeqCst)) && matches!(r, Err((Error::Offline(_), true))) && let (again, true) = proxy::refresh() { r = self.via(&again, &req, sent, stop, limit) }
        let paused = || stop.is_some_and(|s| s.load(Ordering::SeqCst));
        let r = r.map_err(|(e, _)| match e { Error::Offline(_) if paused() => Error::Offline(PAUSED.into()), Error::Offline(m) => Error::Offline(format!("{host}: {m}")), e => e });
        // `QUIET_CLOUD_TRACE=1`: each request and how long it took, on stderr.
        if std::env::var_os("QUIET_CLOUD_TRACE").is_some() {
            let what = match &r { Ok(x) => x.status.to_string(), Err(e) => e.to_string() };
            let path = path.split('?').next().unwrap_or("");
            eprintln!("[cloud] {method} {} {what} {} ms", super::qingyu::share::trace_path(path), t.elapsed().as_millis());
        }
        r
    }
}

/// One request on `agent`; an error says whether it came before anything was sent (the
/// connection, through the proxy or straight, couldn't be made), when another way may be tried.
fn once(agent: &ureq::Agent, req: Request, counted: &dyn Fn(u64), stop: Option<&AtomicBool>, limit: u64) -> std::result::Result<Response, (Error, bool)> {
    let halt = || stop.is_some_and(|s| s.load(Ordering::SeqCst));
    if halt() { return Err((Error::Offline(PAUSED.into()), false)) }
    let mut b = ureq::http::Request::builder().method(req.method.as_str()).uri(&req.url);
    for (k, v) in &req.headers { b = b.header(k, v) }
    let sent = match req.body {
        // Read out as it is written to the connection, so a long upload can say how far it has got.
        Some(body) => {
            // 预签名上传的请求头里可能已带 Content-Length（轻羽云 upload-authorize），再加一个 ureq 会拒发
            if !req.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-length")) {
                b = b.header("Content-Length", body.len().to_string());
            }
            let mut reader = Counted { body: std::io::Cursor::new(body), sent: counted, at: 0, stop };
            agent.run(b.body(ureq::SendBody::from_reader(&mut reader)).map_err(|e| (Error::Other(e.to_string()), false))?)
        }
        None => agent.run(b.body(()).map_err(|e| (Error::Other(e.to_string()), false))?),
    };
    let mut r = sent.map_err(|e| if halt() { (Error::Offline(PAUSED.into()), false) } else { let c = connecting(&e); (offline(e), c) })?;
    let status = r.status().as_u16();
    let headers = r.headers().iter().map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string())).collect();
    // Read a piece at a time, to stop between pieces once paused.
    let mut body = vec![];
    let mut from = r.body_mut().with_config().limit(limit).reader();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        if halt() { return Err((Error::Offline(PAUSED.into()), false)) }
        match std::io::Read::read(&mut from, &mut buf) {
            Ok(0) => break,
            Ok(n) => body.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err((Error::Offline(e.to_string()), false)),
        }
    }
    Ok(Response { status, headers, body })
}

/// Whether `e` came while connecting: the proxy or the host refused, didn't answer, or
/// cut the TLS handshake (a firewall resetting a blocked host does), or a firewall here forbade it.
fn connecting(e: &ureq::Error) -> bool {
    use std::io::ErrorKind::*;
    match e {
        ureq::Error::ConnectionFailed | ureq::Error::HostNotFound | ureq::Error::ConnectProxyFailed(_) | ureq::Error::InvalidProxyUrl => true,
        ureq::Error::Timeout(t) => matches!(t, ureq::Timeout::Connect | ureq::Timeout::Resolve),
        ureq::Error::Io(io) => matches!(io.kind(), ConnectionRefused | ConnectionReset | ConnectionAborted | TimedOut | AddrNotAvailable | NotConnected | HostUnreachable | NetworkUnreachable | PermissionDenied),
        _ => false,
    }
}

/// A request body that counts what has been read out of it.
struct Counted<'a> { body: std::io::Cursor<Vec<u8>>, sent: &'a dyn Fn(u64), at: u64, stop: Option<&'a AtomicBool> }
impl std::io::Read for Counted<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.stop.is_some_and(|s| s.load(Ordering::SeqCst)) { return Err(std::io::Error::other(PAUSED)) }
        let n = self.body.read(buf)?;
        if n > 0 { self.at += n as u64; (self.sent)(self.at) }
        Ok(n)
    }
}

fn offline(e: ureq::Error) -> Error {
    match e {
        ureq::Error::Io(_) | ureq::Error::Timeout(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Tls(_) | ureq::Error::Protocol(_)
        | ureq::Error::ConnectProxyFailed(_) | ureq::Error::InvalidProxyUrl => Error::Offline(e.to_string()),
        e => Error::Other(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_share_connects_through_the_selected_proxy() {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let proxy = format!("http://{}", listener.local_addr().unwrap());
        let listener_thread = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
                    Err(e) => panic!("No connection to the test proxy: {e}"),
                }
            };
            stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap() == 0 || header == "\r\n" { break; }
            }
            stream.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n").unwrap();
            first
        });
        let http = UreqHttp { fixed: UreqHttp::new(Some(&proxy)).fixed, ..UreqHttp::for_public_share() };
        let result = http.send_limited(Request { method: "GET".into(), url: "https://share.qynotes.com/api/public/v1/shares/sample/source".into(), ..Default::default() }, 1024);
        assert!(result.is_err());
        assert!(listener_thread.join().unwrap().starts_with("CONNECT share.qynotes.com:443"));
    }

    /// Each way that couldn't connect is named, after the host: a proxy that isn't there is refused at once.
    #[test]
    fn errors_say_which_host_and_which_ways_failed() {
        let free = || std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let (a, b) = (free(), free());
        let route = Route { proxies: vec![format!("http://127.0.0.1:{a}"), format!("socks5h://127.0.0.1:{b}")], direct: false, bypass: String::new(), from: Source::Pac };
        let http = UreqHttp { fixed: Some(route), ..UreqHttp::new(None) };
        let r = http.send(Request { method: "GET".into(), url: "https://oauth2.googleapis.com/token".into(), headers: vec![], body: None });
        let Err(Error::Offline(m)) = r else { panic!("{r:?}") };
        assert!(m.starts_with(&format!("oauth2.googleapis.com: http://127.0.0.1:{a}: ")) && m.contains(&format!("; socks5h://127.0.0.1:{b}: ")), "{m}");
        assert_eq!(http.agents.lock().unwrap().len(), 2);
    }
}
