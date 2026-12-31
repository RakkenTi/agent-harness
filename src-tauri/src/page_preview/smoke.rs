use super::*;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use tauri::webview::PageLoadEvent;

#[derive(Default, Debug, PartialEq)]
struct Observed {
    io_errors: Vec<std::io::ErrorKind>,
    loads: usize,
    served: usize,
    images: [bool; 2],
    scripts: [bool; 2],
    resized: bool,
    closed: bool,
    removed: bool,
}

fn serve(mut stream: TcpStream, state: &mut Observed, nonce: &str) -> std::io::Result<()> {
    // The listener is nonblocking so we can service the resize deadline.
    // An accepted Winsock socket may also be nonblocking, even with a timeout.
    // Wait for request bytes instead of dropping a connection on WouldBlock.
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    let mut header = [0u8; 8192];
    let mut used = 0;
    while used < header.len() && !header[..used].windows(4).any(|s| s == b"\r\n\r\n") {
        let n = match stream.read(&mut header[used..]) {
            // Browsers may open spare connections without issuing a request.
            Err(e)
                if used == 0
                    && matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
            {
                return Ok(());
            }
            result => result?,
        };
        if n == 0 {
            return Ok(());
        }
        used += n;
    }
    if !header[..used].windows(4).any(|s| s == b"\r\n\r\n") {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let target = std::str::from_utf8(&header[..used])
        .unwrap_or_default()
        .split_ascii_whitespace()
        .nth(1)
        .unwrap_or("");
    let mut mime = "text/plain";
    let mut body = String::new();
    if target == "/fixture" {
        let load = state.served;
        state.served += 1;
        mime = "text/html";
        body = format!(
            "<!doctype html><title>Preview {load}</title><link rel='icon' href='data:,'>\
             <img width='8' height='8' loading='eager' src='/image-{nonce}-{load}.svg'>\
             <script>fetch('/script-{nonce}-{load}',{{cache:'no-store'}})</script>"
        );
    } else {
        for load in 0..2 {
            if target == format!("/image-{nonce}-{load}.svg") {
                state.images[load] = true;
                mime = "image/svg+xml";
                body = "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><rect width='8' height='8'/></svg>".into();
            }
            if target == format!("/script-{nonce}-{load}") {
                state.scripts[load] = true;
                body = "ok".into();
            }
        }
    }
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nCache-Control: no-store, max-age=0\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes())
}

fn exercise(
    page: &tauri::WebviewWindow,
    server: TcpListener,
    active: bool,
    loads: Arc<AtomicUsize>,
) -> Observed {
    let mut state = Observed::default();
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let deadline = Instant::now() + Duration::from_secs(25);
    let mut ready = None;
    while Instant::now() < deadline {
        if let Ok((stream, _)) = server.accept() {
            if let Err(error) = serve(stream, &mut state, &nonce) {
                if state.io_errors.len() < 8 {
                    state.io_errors.push(error.kind());
                }
            }
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
        let index = usize::from(state.resized);
        state.loads = loads.load(Ordering::Acquire);
        if state.loads <= index || !state.images[index] || (active && !state.scripts[index]) {
            continue;
        }
        // The first image request precedes the browser committing the document.
        // Wait for its native load completion and continue draining requests.
        let settled = ready.get_or_insert_with(Instant::now);
        if settled.elapsed() < Duration::from_millis(if index == 1 && !active { 1500 } else { 300 })
        {
            continue;
        }
        if index == 1 {
            break;
        }
        if controls::run(page, controls::Action::Resize, Some(768)).is_err() {
            break;
        }
        let until = deadline.min(Instant::now() + Duration::from_secs(2));
        while Instant::now() < until
            && !controls::size(page).is_ok_and(|s| s.width.abs_diff(768) <= 1)
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        if !controls::size(page).is_ok_and(|s| s.width.abs_diff(768) <= 1)
            || page.is_visible().unwrap_or(true)
            || controls::run(page, controls::Action::Reload, None).is_err()
        {
            break;
        }
        state.resized = true;
        ready = None;
    }
    state
}

#[test]
#[ignore = "Requires an isolated Windows WebView2 desktop. Run each mode in a fresh process."]
fn hidden_loopback_preview() -> anyhow::Result<()> {
    let active = match std::env::var("HARNESS_WEB_FIXTURE").as_deref() {
        Ok("active") => true,
        Ok("static") => false,
        _ => anyhow::bail!("Select a fixture mode."),
    };
    let fixture = tempfile::tempdir()?;
    let path = fixture.path().to_owned();
    let server = TcpListener::bind("127.0.0.1:0")?;
    let url = destination(&format!("http://{}/fixture", server.local_addr()?), active).unwrap();
    server.set_nonblocking(true)?;
    let mut context = tauri::generate_context!();
    context.config_mut().app.windows.clear();
    let (send, receive) = mpsc::channel();
    let app = tauri::Builder::default()
        .any_thread()
        .setup(move |app| {
            let loads = Arc::new(AtomicUsize::new(0));
            let counter = loads.clone();
            let builder = preview(app.handle(), url, active, 390)
                .visible(false)
                .focused(false)
                .on_page_load(move |_, event| {
                    if matches!(event.event(), PageLoadEvent::Finished)
                        && event.url().path() == "/fixture"
                    {
                        counter.fetch_add(1, Ordering::Release);
                    }
                });
            let page = controls::build(builder, fixture).map_err(std::io::Error::other)?;
            let app = app.handle().clone();
            std::thread::spawn(move || {
                let mut state = exercise(&page, server, active, loads);
                state.closed = controls::run(&page, controls::Action::Close, None).is_ok();
                drop(page);
                let cleanup = Instant::now() + Duration::from_secs(13);
                while Instant::now() < cleanup && path.try_exists().unwrap_or(true) {
                    std::thread::sleep(Duration::from_millis(50));
                }
                state.removed = matches!(path.try_exists(), Ok(false));
                let _ = send.send(state);
                app.exit(0);
            });
            Ok(())
        })
        .invoke_handler(guarded(tauri::generate_handler![open_browser]))
        .build(context)?;
    app.run_return(|_, event| {
        if let tauri::RunEvent::ExitRequested {
            code: None, api, ..
        } = event
        {
            api.prevent_exit();
        }
    });
    assert_eq!(
        receive.recv_timeout(Duration::from_secs(2))?,
        Observed {
            io_errors: vec![],
            loads: 2,
            served: 2,
            images: [true; 2],
            scripts: [active; 2],
            resized: true,
            closed: true,
            removed: true,
        }
    );
    Ok(())
}
