//! Linux-only binary transport. All file authority and actual IO remain in App.
use ch_app::{App, CachedMediaRequest, CachedMediaResponse};
use std::sync::Arc;
use tauri::{Manager, http::{self, Method, Request, Response}};

const BYTE_LIMIT:u64=64*1024*1024;
const UNAVAILABLE:&str="Cached media is unavailable.";
fn binary_mime(mime:&str)->bool {
    matches!(mime,"audio/mp4"|"audio/webm"|"audio/ogg"|"audio/mpeg"|"audio/wav"|"video/mp4"|"video/webm"|"application/vnd.contact-hub.emoji+json"|"application/vnd.contact-hub.reaction+json")
}
fn binary_expectation(session:&str,mime:&str,length:&str)->Result<u64,&'static str> {
    if session.len()!=32 || !session.bytes().all(|byte|byte.is_ascii_digit()||(b'a'..=b'f').contains(&byte))
        || !binary_mime(mime) || length.is_empty() || length.len()>8 || !length.bytes().all(|byte|byte.is_ascii_digit()) {return Err(UNAVAILABLE);}
    let size=length.parse::<u64>().map_err(|_|UNAVAILABLE)?;
    let limit=match mime {
        "application/vnd.contact-hub.emoji+json"=>512*1024,
        "application/vnd.contact-hub.reaction+json"=>2*1024*1024,
        _=>BYTE_LIMIT,
    };
    if size==0 || size>limit || size.to_string()!=length {return Err(UNAVAILABLE);}Ok(size)
}
pub(crate) fn trusted_window(window:&tauri::WebviewWindow)->bool {
    window.label()=="main" && window.url().ok().as_ref().and_then(trusted_origin).is_some()
}
fn binary_body(response:CachedMediaResponse,mime:&str,length:u64)->Result<Vec<u8>,&'static str> {
    if response.status!=200 || response.content_range.is_some() || !binary_mime(response.content_type)
        || response.content_type!=mime || response.content_length!=length || response.body.len() as u64!=length
        || length==0 || length>BYTE_LIMIT {return Err(UNAVAILABLE);}Ok(response.body)
}
/// Only the actual calling main webview may materialize a currently valid
/// audio, video or bounded animation session. Expected descriptor fields can refuse, never grant IO.
/// App retains its own original FD/control and actual four-job drain authority.
#[tauri::command]
pub(crate) async fn cached_media_bytes(window:tauri::WebviewWindow,app:tauri::State<'_,Arc<App>>,
    session_id:String,expected_mime:String,expected_length:String)->Result<tauri::ipc::Response,&'static str> {
    let length=binary_expectation(&session_id,&expected_mime,&expected_length)?;
    if !trusted_window(&window) {return Err(UNAVAILABLE);}
    let initial=window.url().ok().and_then(|url|trusted_origin(&url)).ok_or(UNAVAILABLE)?;
    let response=app.cached_media_response(CachedMediaRequest {session_id,range:None,head:false}).await;
    if !trusted_window(&window) || window.url().ok().and_then(|url|trusted_origin(&url))!=Some(initial) {return Err(UNAVAILABLE);}
    let body=binary_body(response,&expected_mime,length)?;
    #[cfg(feature="native-media-smoke")]
    probe::binary_observed();
    Ok(tauri::ipc::Response::new(body))
}

fn available(window: &tauri::WebviewWindow) -> bool {
    trusted_window(window) && window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(true)
}

#[tauri::command]
pub(crate) async fn copy_cached_image(
    window: tauri::WebviewWindow,
    app: tauri::State<'_, Arc<App>>,
    session_id: String,
) -> Result<(), &'static str> {
    use gtk::{gdk_pixbuf::{PixbufLoader, prelude::PixbufLoaderExt}, prelude::WidgetExt};

    if !available(&window) || !app.can_copy_cached_image(&session_id)
    {
        return Err(UNAVAILABLE);
    }
    let body = app.cached_media_response(CachedMediaRequest {
        session_id: session_id.clone(), range: None, head: false,
    }).await;
    if body.status != 200 || body.content_range.is_some()
        || !matches!(body.content_type, "image/png" | "image/jpeg" | "image/webp")
        || body.content_length != body.body.len() as u64 || body.body.is_empty()
        || body.content_length > BYTE_LIMIT
    {
        return Err(UNAVAILABLE);
    }

    let app = app.inner().clone();
    let main = window.clone();
    let (send, receive) = tokio::sync::oneshot::channel();
    window.run_on_main_thread(move || {
        let copy = || {
            if send.is_closed() || !available(&main) || !app.can_copy_cached_image(&session_id)
            {
                return Err(UNAVAILABLE);
            }
            let display = main.gtk_window().map_err(|_| UNAVAILABLE)?.display();
            let clipboard = gtk::Clipboard::default(&display).ok_or(UNAVAILABLE)?;
            let loader = PixbufLoader::with_mime_type(body.content_type).map_err(|_| UNAVAILABLE)?;
            let written = loader.write(&body.body);
            let closed = loader.close();
            written.and(closed).map_err(|_| UNAVAILABLE)?;
            let pixbuf = loader.pixbuf().ok_or(UNAVAILABLE)?;
            if send.is_closed() || !available(&main) {
                return Err(UNAVAILABLE);
            }
            app.publish_cached_image(&session_id, || clipboard.set_image(&pixbuf))
                .then_some(()).ok_or(UNAVAILABLE)
        };
        let result = copy();
        let _ = send.send(result);
    }).map_err(|_| UNAVAILABLE)?;
    receive.await.map_err(|_| UNAVAILABLE)?
}

#[tauri::command]
pub(crate) async fn show_cached_media_folder(
    window: tauri::WebviewWindow,
    app: tauri::State<'_, Arc<App>>,
    session_id: String,
) -> Result<(), &'static str> {
    use gtk::gio::{AppInfo, AppLaunchContext, Cancellable};

    if !available(&window) {
        return Err(UNAVAILABLE);
    }
    let app = app.inner().clone();
    let main = window.clone();
    let (send, receive) = tokio::sync::oneshot::channel();
    window.run_on_main_thread(move || {
        let mut send = Some(send);
        if available(&main) {
            app.show_cached_media_folder(&session_id, |folder| {
                let Ok(uri) = url::Url::from_directory_path(folder) else { return false; };
                let Some(response) = send.take() else { return false; };
                if response.is_closed() { return false; }
                AppInfo::launch_default_for_uri_async(uri.as_str(), None::<&AppLaunchContext>, None::<&Cancellable>, move |result| {
                    let _ = response.send(result.map_err(|_| UNAVAILABLE));
                });
                true
            });
        }
        if let Some(send) = send {
            let _ = send.send(Err(UNAVAILABLE));
        }
    }).map_err(|_| UNAVAILABLE)?;
    receive.await.map_err(|_| UNAVAILABLE)?
}

#[tauri::command]
pub(crate) async fn show_account_cache_folder(
    window: tauri::WebviewWindow,
    app: tauri::State<'_, Arc<App>>,
    account_id: String,
) -> Result<(), &'static str> {
    use gtk::gio::{AppInfo, AppLaunchContext, Cancellable};

    if !available(&window) { return Err(UNAVAILABLE); }
    let folder = app.capture_cache_folder(&account_id).await.ok_or(UNAVAILABLE)?;
    let app = app.inner().clone();
    let main = window.clone();
    let (send, receive) = tokio::sync::oneshot::channel();
    window.run_on_main_thread(move || {
        let mut send = Some(send);
        if available(&main) {
            app.show_cache_folder(&folder, |path| {
                let Ok(uri) = url::Url::from_directory_path(path) else { return };
                let Some(response) = send.take() else { return };
                if response.is_closed() { return; }
                AppInfo::launch_default_for_uri_async(
                    uri.as_str(), None::<&AppLaunchContext>, None::<&Cancellable>, move |result| {
                        let _ = response.send(result.map_err(|_| UNAVAILABLE));
                    },
                );
            });
        }
        if let Some(send) = send { let _ = send.send(Err(UNAVAILABLE)); }
    }).map_err(|_| UNAVAILABLE)?;
    receive.await.map_err(|_| UNAVAILABLE)?
}

fn trusted_origin(url:&url::Url)->Option<&'static str> {
    if !url.username().is_empty() || url.password().is_some()
        || url.query().is_some() || url.fragment().is_some()
        // Tauri 2.12's App(index.html) deliberately uses bare tauri://localhost;
        // its non-special URL path is empty, and the asset resolver serves index.
        || !matches!(url.path(),""|"/"|"/index.html") {return None;}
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
        if context.webview_label()!="main" {
            #[cfg(feature="native-media-smoke")]
            probe::record(&request,"webview_label",&denied(403,head),None);
            responder.respond(wire(denied(403,head),None));return;
        }
        let parsed=match parse(&request) {Ok(parsed)=>parsed,Err(status)=>{
            #[cfg(feature="native-media-smoke")]
            probe::record(&request,"request_framing",&denied(status,head),None);
            responder.respond(wire(denied(status,head),None));return;
        }};
        let handle=context.app_handle().clone();
        let Some(app)=handle.try_state::<Arc<App>>().map(|state|state.inner().clone()) else {
            #[cfg(feature="native-media-smoke")]
            probe::record(&request,"app_state",&denied(503,head),None);
            responder.respond(wire(denied(503,head),None));return;
        };
        // URL dispatcher getters run on the async worker; never block the UI
        // thread on App IO or add a second IO pool/queue here.
        tauri::async_runtime::spawn(async move {
            let Some(webview)=handle.get_webview_window("main") else {
                #[cfg(feature="native-media-smoke")]
                probe::record(&request,"missing_main",&denied(403,head),None);
                responder.respond(wire(denied(403,head),None));return;
            };
            let current_url=webview.url().ok();
            let origin=current_url.as_ref().and_then(trusted_origin);
            let Some(origin)=origin.filter(|origin|origin_matches(&request,origin)) else {
                #[cfg(feature="native-media-smoke")]
                probe::record(&request,"initial_origin",&denied(403,head),current_url.as_ref());
                responder.respond(wire(denied(403,head),None));return;
            };
            let response=app.cached_media_response(parsed).await;
            let final_url=webview.url().ok();
            if final_url.as_ref().and_then(trusted_origin)!=Some(origin) {
                #[cfg(feature="native-media-smoke")]
                probe::record(&request,"final_origin",&denied(403,head),final_url.as_ref());
                responder.respond(wire(denied(403,head),None));return;
            }
            #[cfg(feature="native-media-smoke")]
            probe::record(&request,"app_response",&response,final_url.as_ref());
            responder.respond(wire(response,Some(origin)));
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(uri:&str)->Request<Vec<u8>> {Request::builder().uri(uri).body(Vec::new()).unwrap()}
    #[test]
    fn binary_descriptor_expectations_are_only_strict_bounded_negative_checks() {
        let session="0123456789abcdef0123456789abcdef";
        assert_eq!(binary_expectation(session,"audio/wav","67108864"),Ok(BYTE_LIMIT));
        for length in ["","0","01","+1","-1","1.0"," 1","67108865","18446744073709551615"] {assert!(binary_expectation(session,"audio/wav",length).is_err());}
        assert_eq!(binary_expectation(session,"application/vnd.contact-hub.reaction+json","2097152"),Ok(2*1024*1024));
        assert!(binary_expectation(session,"application/vnd.contact-hub.reaction+json","2097153").is_err());
        assert_eq!(binary_expectation(session,"application/vnd.contact-hub.emoji+json","524288"),Ok(512*1024));
        assert!(binary_expectation(session,"application/vnd.contact-hub.emoji+json","524289").is_err());
        for mime in ["image/png","application/json","audio/x-wav","audio/wav; codecs=1","text/plain",""] {assert!(binary_expectation(session,mime,"1").is_err());}
        for session in ["0123456789abcdef0123456789abcdeF","../private","0123456789abcdef0123456789abcdef?path=x"] {assert!(binary_expectation(session,"audio/wav","1").is_err());}
        for mime in ["audio/mp4","audio/webm","audio/ogg","audio/mpeg","audio/wav","video/mp4","video/webm"] {assert!(binary_expectation(session,mime,"1").is_ok());}
    }
    #[test]
    fn binary_response_requires_actual_full_safe_bytes_and_exact_descriptor() {
        fn response()->CachedMediaResponse {CachedMediaResponse {status:200,content_type:"audio/wav",content_length:3,content_range:None,body:vec![1,2,3]}}
        assert_eq!(binary_body(response(),"audio/wav",3).unwrap(),vec![1,2,3]);
        assert!(binary_body(response(),"video/webm",3).is_err());
        assert!(binary_body(response(),"audio/wav",2).is_err());
        for status in [206,403,404,409,415,500,503] {let mut value=response();value.status=status;assert!(binary_body(value,"audio/wav",3).is_err());}
        let mut value=response();value.content_range=Some("bytes 0-2/3".into());assert!(binary_body(value,"audio/wav",3).is_err());
        let mut value=response();value.body.pop();assert!(binary_body(value,"audio/wav",3).is_err());
        let mut value=response();value.content_type="image/png";assert!(binary_body(value,"image/png",3).is_err());
        let mut value=response();value.body.clear();value.content_length=0;assert!(binary_body(value,"audio/wav",0).is_err());
    }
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
        let bundled_root=url::Url::parse("tauri://localhost").unwrap();
        assert_eq!(bundled_root.path(),"");
        assert_eq!(trusted_origin(&bundled_root),Some("tauri://localhost"));
        assert_eq!(trusted_origin(&url::Url::parse("tauri://localhost/").unwrap()),Some("tauri://localhost"));
        assert_eq!(trusted_origin(&url::Url::parse("tauri://localhost/index.html").unwrap()),Some("tauri://localhost"));
        for bad in ["https://example.invalid/","tauri://localhost/foreign","tauri://localhost/?x=1","tauri://user@localhost/","tauri://localhost/#x",
            "tauri://localhost?x=1","tauri://localhost#x","tauri://localhost:123","tauri://user@localhost"] {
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
    use tauri::http::{self,Method,Request};
    static TOTAL:AtomicUsize=AtomicUsize::new(0);
    static FULL:AtomicUsize=AtomicUsize::new(0);
    static RANGE:AtomicUsize=AtomicUsize::new(0);
    static BINARY:AtomicUsize=AtomicUsize::new(0);
    static LAST:std::sync::Mutex<Option<String>>=std::sync::Mutex::new(None);
    // Finite classifications only: never serialize a private URL, path, query,
    // fragment, Origin/Range value or the session capability in diagnostics.
    pub(crate) fn location(url:Option<&url::Url>)->String {
        let Some(url)=url else {return "unavailable".into();};
        let scheme=match url.scheme() {"tauri"=>"tauri","http"=>"http","ch-media"=>"ch-media",_=>"other"};
        let host=match url.host_str() {Some("localhost")=>"localhost",Some("127.0.0.1")=>"127.0.0.1",None=>"none",_=>"other"};
        let path=match url.path() {""=>"empty","/"=>"root","/index.html"=>"index",_=>"other"};
        let port=match url.port() {None=>"none",Some(5173)=>"dev",_=>"other"};
        format!("scheme={scheme} host={host} path={path} port={port} query={} fragment={}",url.query().is_some(),url.fragment().is_some())
    }
    pub(super) fn record(request:&Request<Vec<u8>>,stage:&'static str,response:&ch_app::CachedMediaResponse,current:Option<&url::Url>) {
        let ranged=request.method()==Method::GET && request.headers().contains_key(http::header::RANGE);
        if response.status==200 && !response.body.is_empty() {FULL.fetch_add(1,Ordering::Relaxed);}
        if ranged && response.status==206 && !response.body.is_empty() {RANGE.fetch_add(1,Ordering::Relaxed);}
        let number=TOTAL.fetch_add(1,Ordering::Relaxed);
        let method=match request.method().as_str() {"GET"=>"GET","HEAD"=>"HEAD",_=>"other"};
        let scheme=match request.uri().scheme_str() {Some("ch-media")=>"ch-media",None=>"none",_=>"other"};
        let host=match request.uri().host() {Some("localhost")=>"localhost",None=>"none",_=>"other"};
        let path=request.uri().path();
        let path=if path.len()==33 && path.starts_with('/') && path.as_bytes()[1..].iter().all(|b|b.is_ascii_digit() || (b'a'..=b'f').contains(b)) {"session"} else {"other"};
        let origin=match request.headers().get(http::header::ORIGIN).map(http::HeaderValue::as_bytes) {
            None=>"absent",Some(b"tauri://localhost")=>"tauri",Some(b"http://127.0.0.1:5173")=>"dev",Some(b"null")=>"null",_=>"other",
        };
        let (full,ranges)=counts();
        let line=format!("stage={stage} method={method} scheme={scheme} host={host} path={path} origin={origin} range={ranged} status={} body={} full={full} ranges={ranges} current=[{}]",response.status,!response.body.is_empty(),location(current));
        { *LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner)=Some(line.clone()); }
        if number<64 {eprintln!("native-media-probe: {line}");}
    }
    pub(crate) fn counts()->(usize,usize) {(FULL.load(Ordering::Relaxed),RANGE.load(Ordering::Relaxed))}
    pub(crate) fn binary_observed() {BINARY.fetch_add(1,Ordering::Relaxed);}
    pub(crate) fn binary_count()->usize {BINARY.load(Ordering::Relaxed)}
    pub(crate) fn total()->usize {TOTAL.load(Ordering::Relaxed)}
    pub(crate) fn last()->String {LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().unwrap_or_else(||"none".into())}

    #[cfg(test)]
    #[test]
    fn diagnostic_location_never_serializes_private_url_parts() {
        let url=url::Url::parse("tauri://private.invalid/private-path?private-query#private-fragment").unwrap();
        assert_eq!(location(Some(&url)),"scheme=tauri host=other path=other port=none query=true fragment=true");
        assert_eq!(location(Some(&url::Url::parse("tauri://localhost").unwrap())),"scheme=tauri host=localhost path=empty port=none query=false fragment=false");
        assert_eq!(location(None),"unavailable");
    }
}
