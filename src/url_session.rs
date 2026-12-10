//! One file fetched with the system's NSURLSession, where there is no curl to
//! run (iOS: an app cannot start other programs). What `update::curl_command`
//! asks of curl holds here too: HTTPS only (`testing` also allows http, as far
//! as App Transport Security lets it), 15 s to connect, 30 min in all, an
//! HTTP error status fails; the system's proxy settings apply by themselves.

use objc2_foundation::{NSError, NSHTTPURLResponse, NSString, NSURL, NSURLResponse, NSURLSession, NSURLSessionConfiguration};
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

/// Fetches `url` into `to` (replaced), calling `received` with the bytes so far
/// every 250 ms while it arrives. Blocks: not for the main thread.
pub fn download(url: &str, to: &Path, testing: bool, received: impl Fn(u64)) -> Result<(), String> {
    if !(url.starts_with("https://") || testing && url.starts_with("http://")) { return Err(format!("{url}: not https")); }
    objc2::rc::autoreleasepool(|_| {
        let ns_url = NSURL::URLWithString(&NSString::from_str(url)).ok_or_else(|| format!("{url}: not a URL"))?;
        let config = NSURLSessionConfiguration::defaultSessionConfiguration();
        config.setTimeoutIntervalForRequest(15.);
        config.setTimeoutIntervalForResource(1800.);
        let session = NSURLSession::sessionWithConfiguration(&config);
        let (tx, rx) = mpsc::channel::<Result<(), String>>();
        let to = to.to_path_buf();
        // The downloaded file is the system's only until the handler returns: it is moved out there.
        let done = block2::RcBlock::new(move |file: *mut NSURL, resp: *mut NSURLResponse, err: *mut NSError| {
            let (file, resp, err) = unsafe { (file.as_ref(), resp.as_ref(), err.as_ref()) };
            let got = match (err, file) {
                (Some(e), _) => Err(e.localizedDescription().to_string()),
                (None, None) => Err("no file".into()),
                (None, Some(file)) => match resp.and_then(|r| r.downcast_ref::<NSHTTPURLResponse>()).map(|r| r.statusCode()) {
                    Some(s) if !(200..300).contains(&s) => Err(format!("HTTP {s}")),
                    _ => file.path().ok_or_else(|| "no file".to_string()).and_then(|p| {
                        let from = std::path::PathBuf::from(p.to_string());
                        std::fs::rename(&from, &to).or_else(|_| std::fs::copy(&from, &to).map(|_| ())).map_err(|e| e.to_string())
                    }),
                },
            };
            let _ = tx.send(got);
        });
        // SAFETY: the handler only moves a file and sends on a channel, from whichever thread the session picks.
        let task = unsafe { session.downloadTaskWithURL_completionHandler(&ns_url, &done) };
        task.resume();
        session.finishTasksAndInvalidate();
        loop {
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(got) => return got,
                Err(mpsc::RecvTimeoutError::Timeout) => received(task.countOfBytesReceived().max(0) as u64),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err("the download ended without an answer".into()),
            }
        }
    })
}

/// Cloud sync's [`Http`](fdl_core::remote::Http) on iOS: one NSURLSession for
/// the whole run, so its connections are kept open between a sync's requests
/// (what `UreqHttp` does on the desktop) and the system's proxy, VPN and
/// cellular settings apply. No cookies, no cache: the API is reached with a
/// bearer token. Blocks the calling thread, never the main one.
pub struct NsHttp { session: objc2::rc::Retained<NSURLSession> }

// SAFETY: NSURLSession is documented as thread-safe; the struct holds nothing else.
unsafe impl Send for NsHttp {}
unsafe impl Sync for NsHttp {}

impl NsHttp {
    pub fn new() -> Self {
        let config = NSURLSessionConfiguration::ephemeralSessionConfiguration();
        config.setTimeoutIntervalForRequest(30.);
        config.setTimeoutIntervalForResource(300.);
        config.setHTTPShouldSetCookies(false);
        NsHttp { session: NSURLSession::sessionWithConfiguration(&config) }
    }
}

impl fdl_core::remote::Http for NsHttp {
    fn send(&self, req: fdl_core::remote::Request) -> fdl_core::remote::Result<fdl_core::remote::Response> {
        use fdl_core::remote::{Error, Response};
        use objc2_foundation::{NSData, NSMutableURLRequest};
        let t = web_time::Instant::now();
        let (method, path) = (req.method.clone(), req.url.split('?').next().unwrap_or("").to_string());
        let r = objc2::rc::autoreleasepool(|_| {
            let url = NSURL::URLWithString(&NSString::from_str(&req.url)).ok_or_else(|| Error::Other(format!("{}: not a URL", req.url)))?;
            let r = NSMutableURLRequest::requestWithURL(&url);
            r.setHTTPMethod(&NSString::from_str(&req.method));
            r.setValue_forHTTPHeaderField(Some(&NSString::from_str(concat!("Quiet/", env!("CARGO_PKG_VERSION")))), &NSString::from_str("User-Agent"));
            for (k, v) in &req.headers { r.setValue_forHTTPHeaderField(Some(&NSString::from_str(v)), &NSString::from_str(k)); }
            if let Some(b) = &req.body { r.setHTTPBody(Some(&NSData::with_bytes(b))); }
            let (tx, rx) = mpsc::channel::<fdl_core::remote::Result<Response>>();
            let done = block2::RcBlock::new(move |data: *mut NSData, resp: *mut NSURLResponse, err: *mut NSError| {
                let (data, resp, err) = unsafe { (data.as_ref(), resp.as_ref(), err.as_ref()) };
                let got = match (err, resp.and_then(|r| r.downcast_ref::<NSHTTPURLResponse>())) {
                    (Some(e), _) => {
                        let m = e.localizedDescription().to_string();
                        // NSURLErrorDomain: no network, the host not found or not reached, timed out, TLS.
                        Err(if e.domain().to_string() == "NSURLErrorDomain" { Error::Offline(m) } else { Error::Other(m) })
                    }
                    (None, None) => Err(Error::Other("no answer".into())),
                    (None, Some(h)) => {
                        let fields = h.allHeaderFields();
                        let headers = fields.allKeys().iter().filter_map(|k| {
                            let v = fields.objectForKey(&k)?;
                            Some((k.downcast_ref::<NSString>()?.to_string(), v.downcast_ref::<NSString>()?.to_string()))
                        }).collect();
                        Ok(Response { status: h.statusCode().clamp(0, 999) as u16, headers, body: data.map(|d| d.to_vec()).unwrap_or_default() })
                    }
                };
                let _ = tx.send(got);
            });
            // SAFETY: the handler only reads what it is given and sends on a channel, on the session's queue.
            let task = unsafe { self.session.dataTaskWithRequest_completionHandler(&r, &done) };
            task.resume();
            rx.recv().unwrap_or_else(|_| Err(Error::Other("the request ended without an answer".into())))
        });
        // `QUIET_CLOUD_TRACE=1`: each request and how long it took, as on the desktop.
        if std::env::var_os("QUIET_CLOUD_TRACE").is_some() {
            let what = match &r { Ok(x) => x.status.to_string(), Err(e) => e.to_string() };
            let path = path.split_once("://").map_or("", |(_, p)| p.find('/').map_or("", |i| &p[i..]));
            eprintln!("[cloud] {method} {} {what} {} ms", fdl_core::remote::qingyu::share::trace_path(path), t.elapsed().as_millis());
        }
        r
    }
}

use objc2::{ClassType, runtime::ProtocolObject};
use objc2_foundation::{NSObject, NSObjectProtocol, NSURLRequest, NSURLSessionDelegate, NSURLSessionTask, NSURLSessionTaskDelegate};

objc2::define_class!(
    #[unsafe(super(NSObject))]
    struct ShareNoRedirect;

    unsafe impl NSObjectProtocol for ShareNoRedirect {}
    unsafe impl NSURLSessionDelegate for ShareNoRedirect {}
    unsafe impl NSURLSessionTaskDelegate for ShareNoRedirect {
        #[unsafe(method(URLSession:task:willPerformHTTPRedirection:newRequest:completionHandler:))]
        fn refuse_redirect(&self, _: &NSURLSession, _: &NSURLSessionTask, _: &NSHTTPURLResponse, _: &NSURLRequest,
            completion: &block2::DynBlock<dyn Fn(*mut NSURLRequest)>) {
            completion.call((std::ptr::null_mut(),));
        }
    }
);

/// A public share uses iOS's proxy and VPN settings. Save response bytes to
/// URLSession's temporary file so a response cannot exhaust memory.
pub struct PublicShareHttp(NsHttp);

impl PublicShareHttp {
    pub fn new() -> Self {
        let config = NSURLSessionConfiguration::ephemeralSessionConfiguration();
        config.setTimeoutIntervalForRequest(30.);
        config.setTimeoutIntervalForResource(120.);
        config.setHTTPShouldSetCookies(false);
        let delegate: objc2::rc::Retained<ShareNoRedirect> = unsafe { objc2::msg_send![ShareNoRedirect::class(), new] };
        // The delegate has no state and the session creates its own serial queue.
        let session = unsafe { NSURLSession::sessionWithConfiguration_delegate_delegateQueue(
            &config, Some(ProtocolObject::from_ref(&*delegate)), None) };
        Self(NsHttp { session })
    }

    pub fn send_limited(&self, req: fdl_core::remote::Request, limit: u64) -> fdl_core::remote::Result<fdl_core::remote::Response> {
        use fdl_core::remote::{Error, Response};
        use objc2_foundation::NSMutableURLRequest;
        objc2::rc::autoreleasepool(|_| {
            let url = NSURL::URLWithString(&NSString::from_str(&req.url)).ok_or_else(|| Error::Other("Invalid share URL".into()))?;
            let request = NSMutableURLRequest::requestWithURL(&url);
            request.setHTTPMethod(&NSString::from_str(&req.method));
            let (tx, rx) = mpsc::channel();
            let done = block2::RcBlock::new(move |file: *mut NSURL, reply: *mut NSURLResponse, error: *mut NSError| {
                let (file, reply, error) = unsafe { (file.as_ref(), reply.as_ref(), error.as_ref()) };
                let read = || {
                    if let Some(e) = error { return Err(Error::Offline(e.localizedDescription().to_string())) }
                    let status = reply.and_then(|r| r.downcast_ref::<NSHTTPURLResponse>())
                        .ok_or_else(|| Error::Other("No HTTP response".into()))?.statusCode().clamp(0, 999) as u16;
                    let body = if status == 200 {
                        let path = file.and_then(NSURL::path).ok_or_else(|| Error::Other("No response file".into()))?;
                        fdl_core::store::read_bounded(Path::new(&path.to_string()), limit).map_err(|e| Error::Other(e.to_string()))?
                    } else { vec![] };
                    Ok(Response { status, body, ..Default::default() })
                };
                let _ = tx.send(read());
            });
            // The callback only reads its temporary file and sends back owned bytes.
            let task = unsafe { self.0.session.downloadTaskWithRequest_completionHandler(&request, &done) };
            task.resume();
            loop {
                match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(result) => return result,
                    Err(mpsc::RecvTimeoutError::Timeout) if task.countOfBytesReceived().max(0) as u64 > limit => {
                        task.cancel();
                        return Err(Error::Other("Share response exceeds its size limit".into()));
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Error::Other("No HTTP response".into())),
                }
            }
        })
    }
}

impl Drop for PublicShareHttp {
    fn drop(&mut self) { self.0.session.finishTasksAndInvalidate(); }
}
