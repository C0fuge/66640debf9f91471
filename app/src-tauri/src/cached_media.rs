//! Linux-only binary transport. All file authority and actual IO remain in App.
use ch_app::{App, CachedMediaRequest, CachedMediaResponse};
use std::sync::Arc;
use tauri::{Manager, http::{self, Method, Request, Response}};

fn trusted_origin(url:&url::Url)->Option<&'static str> {
    if !url.username().is_empty() || url.password().is_some()
        || url.query().is_some() || url.fragment().is_some()
        || !matches!(url.path(),"/"|"/index.html") {return None;}
    if url.scheme()=="tauri" && url.host_str()==Some("localhost") && url.port().is_none() {return Some("tauri://localhost");}
    #[cfg(debug_assertions)]
    if url.scheme()=="http" && url.host_str()==Some("127.0.0.1") && url.port()==Some(5173) {
        return Some("http://127.0.0.1:5173");
    }
    None
}

fn parse(request:&Request<Vec<u8>>)->Result<CachedMediaRequest,u16> {
    let head=request.method()==Method::HEAD;
    if !head && request.method()!=Method::GET {return Err(405);}
    if !request.body().is_empty() {return Err(400);}
    let uri=request.uri().to_string();
    let token=uri.strip_prefix("ch-media://localhost/").ok_or(404u16)?;
    if token.len()!=32 || !token.bytes().all(|b|b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {return Err(404);}
    let range=if head {None} else {
        let mut values=request.headers().get_all(http::header::RANGE).iter();
        match (values.next(),values.next()) {
            (None,None)=>None,
            (Some(value),None)=>{
                let value=value.to_str().map_err(|_|416u16)?;
                if value.len()>128 {return Err(416);}
                Some(value.to_owned())
            }
            _=>return Err(416),
        }
    };
    Ok(CachedMediaRequest {session_id:token.into(),range,head})
}

fn origin_matches(request:&Request<Vec<u8>>,trusted:&str)->bool {
    let mut origins=request.headers().get_all(http::header::ORIGIN).iter();
    match (origins.next(),origins.next()) {
        (None,None)=>true,
        (Some(value),None)=>value.as_bytes()==trusted.as_bytes(),
        _=>false,
    }
}

fn denied(status:u16,head:bool)->CachedMediaResponse {
    let text=b"Cached media unavailable";
    CachedMediaResponse {status,content_type:"text/plain; charset=utf-8",content_length:text.len() as u64,
        content_range:None,body:if head {Vec::new()} else {text.to_vec()}}
}

fn wire(response:CachedMediaResponse,origin:Option<&str>)->Response<Vec<u8>> {
    let mut builder=Response::builder().status(response.status)
        .header(http::header::CONTENT_TYPE,response.content_type)
        .header(http::header::CONTENT_LENGTH,response.content_length)
        .header(http::header::ACCEPT_RANGES,"bytes")
        .header(http::header::CACHE_CONTROL,"no-store")
        .header("X-Content-Type-Options","nosniff");
    if let Some(range)=response.content_range {builder=builder.header(http::header::CONTENT_RANGE,range);}
    // Only a fixed, checked local origin; no user-controlled reflection/credentials.
    if let Some(origin)=origin {builder=builder.header(http::header::ACCESS_CONTROL_ALLOW_ORIGIN,origin);}
    builder.body(response.body).expect("fixed media response headers")
}

pub(crate) fn register(builder:tauri::Builder<tauri::Wry>)->tauri::Builder<tauri::Wry> {
    builder.register_asynchronous_uri_scheme_protocol("ch-media",|context,request,responder| {
        let head=request.method()==Method::HEAD;
        if context.webview_label()!="main" {responder.respond(wire(denied(403,head),None));return;}
        let parsed=match parse(&request) {Ok(parsed)=>parsed,Err(status)=>{responder.respond(wire(denied(status,head),None));return;}};
        let handle=context.app_handle().clone();
        let Some(app)=handle.try_state::<Arc<App>>().map(|state|state.inner().clone()) else {
            responder.respond(wire(denied(503,head),None));return;
        };
        // URL dispatcher getters run on the async worker; never block the UI
        // thread on App IO or add a second IO pool/queue here.
        tauri::async_runtime::spawn(async move {
            let Some(webview)=handle.get_webview_window("main") else {responder.respond(wire(denied(403,head),None));return;};
            let origin=webview.url().ok().as_ref().and_then(trusted_origin);
            let Some(origin)=origin.filter(|origin|origin_matches(&request,origin)) else {
                responder.respond(wire(denied(403,head),None));return;
            };
            #[cfg(feature="native-media-smoke")]
            let ranged=parsed.range.is_some();
            let response=app.cached_media_response(parsed).await;
            if webview.url().ok().as_ref().and_then(trusted_origin)!=Some(origin) {
                responder.respond(wire(denied(403,head),None));return;
            }
            #[cfg(feature="native-media-smoke")]
            probe::record(&response,ranged);
            responder.respond(wire(response,Some(origin)));
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(uri:&str)->Request<Vec<u8>> {Request::builder().uri(uri).body(Vec::new()).unwrap()}
    #[test]
    fn exact_route_and_request_framing_never_accept_path_authority() {
        let good="ch-media://localhost/0123456789abcdef0123456789abcdef";
        assert_eq!(parse(&request(good)).unwrap().session_id,"0123456789abcdef0123456789abcdef");
        for bad in ["ch-media://other/0123456789abcdef0123456789abcdef", "ch-media://localhost/0123456789abcdef0123456789abcdeF",
            "ch-media://localhost/0123456789abcdef0123456789abcdef?path=x", "ch-media://localhost/%30123456789abcdef0123456789abcdef",
            "ch-media://localhost/0123456789abcdef0123456789abcdef/", "ch-media://user@localhost/0123456789abcdef0123456789abcdef",
            "ch-media://localhost:123/0123456789abcdef0123456789abcdef"] {assert!(parse(&request(bad)).is_err(),"{bad}");}
        let post=Request::builder().method("POST").uri(good).body(Vec::new()).unwrap();assert!(matches!(parse(&post),Err(405)));
        let body=Request::builder().uri(good).body(vec![1]).unwrap();assert!(matches!(parse(&body),Err(400)));
        let duplicate=Request::builder().uri(good).header("Range","bytes=0-1").header("Range","bytes=2-3").body(Vec::new()).unwrap();
        assert!(matches!(parse(&duplicate),Err(416)));
        let head=Request::builder().method("HEAD").uri(good).header("Range","ignored").body(Vec::new()).unwrap();
        assert!(parse(&head).unwrap().range.is_none());
        let response=wire(denied(404,true),None);assert!(response.body().is_empty());assert_eq!(response.headers()["Content-Length"],"24");
    }
    #[test]
    fn origin_checks_current_trusted_local_document_and_exact_optional_header() {
        assert_eq!(trusted_origin(&url::Url::parse("tauri://localhost/index.html").unwrap()),Some("tauri://localhost"));
        for bad in ["https://example.invalid/","tauri://localhost/foreign","tauri://localhost/?x=1","tauri://user@localhost/","tauri://localhost/#x"] {
            assert_eq!(trusted_origin(&url::Url::parse(bad).unwrap()),None);
        }
        let bare=request("ch-media://localhost/0123456789abcdef0123456789abcdef");assert!(origin_matches(&bare,"tauri://localhost"));
        for bad in ["null","*","https://example.invalid","tauri://localhost.evil"] {
            let value=Request::builder().header("Origin",bad).body(Vec::new()).unwrap();assert!(!origin_matches(&value,"tauri://localhost"));
        }
        let good=Request::builder().header("Origin","tauri://localhost").body(Vec::new()).unwrap();assert!(origin_matches(&good,"tauri://localhost"));
    }
}

// Feature-only observation of actual protocol replies, not an IO/lifetime guard.
#[cfg(feature="native-media-smoke")]
pub(crate) mod probe {
    use std::sync::atomic::{AtomicUsize,Ordering};
    static FULL:AtomicUsize=AtomicUsize::new(0);
    static RANGE:AtomicUsize=AtomicUsize::new(0);
    pub(super) fn record(response:&ch_app::CachedMediaResponse,ranged:bool) {
        if response.status==200 && !response.body.is_empty() {FULL.fetch_add(1,Ordering::Relaxed);}
        if ranged && response.status==206 && !response.body.is_empty() {RANGE.fetch_add(1,Ordering::Relaxed);}
    }
    pub(crate) fn counts()->(usize,usize) {(FULL.load(Ordering::Relaxed),RANGE.load(Ordering::Relaxed))}
}
