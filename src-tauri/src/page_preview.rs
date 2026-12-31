//! A separate, disposable webview for user-entered documentation or a running
//! local preview. No content is returned to the composer, workers or history.
use std::sync::Mutex;
use tauri::{
    AppHandle, Manager, Url, WebviewUrl, WebviewWindowBuilder,
    ipc::Invoke,
    webview::{NewWindowResponse, PermissionResponse},
};
const LABEL: &str = "page-preview";
#[cfg(windows)]
struct Session {
    id: uuid::Uuid,
    origin: String,
    active: bool,
}
#[cfg(windows)]
static OPENING: Mutex<Option<Session>> = Mutex::new(None);
#[cfg(not(windows))]
static OPENING: Mutex<()> = Mutex::new(());

pub(crate) fn guarded(
    dispatch: impl Fn(Invoke) -> bool + Send + Sync + 'static,
) -> impl Fn(Invoke) -> bool + Send + Sync + 'static {
    move |request| {
        if request.message.webview().label() == LABEL {
            request
                .resolver
                .reject("Application commands are unavailable in the browser.");
            return true;
        }
        dispatch(request)
    }
}

fn eligible(url: &Url, active: bool) -> bool {
    let host = url.host_str().unwrap_or("");
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    if url.scheme() == "http" {
        return matches!(host, "127.0.0.1" | "localhost" | "[::1]")
            && matches!(url.port(), Some(1024..=65535))
            && url.port() != Some(18765);
    }
    !active
        && url.scheme() == "https"
        && url.port().is_none()
        && url.domain().is_some()
        && host.contains('.')
        && !host.ends_with('.')
        && !host.ends_with(".localhost")
        && !host.ends_with(".local")
}

fn destination(value: &str, active: bool) -> Option<Url> {
    if value.len() > 2048
        || !value.is_ascii()
        || value.contains(['\\', '?', '#', '@'])
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let url = Url::parse(value).ok()?;
    (eligible(&url, active) && (url.as_str() == value || url.as_str() == format!("{value}/")))
        .then_some(url)
}

fn permits(origin: &Url, next: &Url, active: bool) -> bool {
    eligible(next, active) && next.origin() == origin.origin()
}

fn open(app: AppHandle, url: Url, active: bool, width: u16) -> Result<(), String> {
    let guard = OPENING
        .try_lock()
        .map_err(|_| "Another preview is opening.")?;
    let origin = url.origin().ascii_serialization();
    if let Some(page) = app.get_webview_window(LABEL) {
        let _ = page.set_focus();
        return Err("Close the existing preview before opening another page.".into());
    }
    let mode = if active {
        "Local scripts are enabled. The page can make network requests."
    } else {
        "Scripts are disabled. The page can still load remote resources."
    };
    let accepted=rfd::MessageDialog::new()
        .set_title("Open a browser preview?")
        .set_description(format!("{origin}\n\n{}\n\n{mode} Only open pages you trust. Do not enter credentials or select private files. No chat or project context is sent.", url.path()))
        .set_buttons(rfd::MessageButtons::YesNo).show()==rfd::MessageDialogResult::Yes;
    if !accepted {
        return Err("Preview cancelled.".into());
    }
    #[cfg(windows)]
    if !app.get_webview_window("main").is_some_and(|window| window.is_visible().unwrap_or(false)) {
        return Err("Return to the main window to open a preview.".into());
    }
    // Isolate even older WebView2 runtimes where the request to use
    // InPrivate mode can be ignored. Never share Harness's data directory.
    let builder = preview(&app, url, active, width);
    #[cfg(windows)]
    {
        let mut guard = guard;
        let directory = tempfile::tempdir().map_err(|_| "Cannot isolate this preview.")?;
        controls::build(builder, directory)?;
        *guard = Some(Session { id: uuid::Uuid::new_v4(), origin, active });
    }
    #[cfg(not(windows))]
    {
        builder.build().map_err(|_| "The system webview could not open this page.")?;
        drop(guard);
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) mod controls;

fn preview(
    app: &AppHandle,
    url: Url,
    active: bool,
    width: u16,
) -> WebviewWindowBuilder<'_, tauri::Wry, AppHandle> {
    let origin = url.origin().ascii_serialization();
    let builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::External(url.clone()))
        .title(format!("Preview — {origin}"))
        .inner_size(width as f64, 750.0)
        .min_inner_size(320.0, 280.0)
        .prevent_overflow()
        .incognito(true)
        .devtools(false)
        .on_navigation(move |next| permits(&url, next, active))
        .on_permission_request(|_, _| PermissionResponse::Deny)
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_download(|_, _| false);
    if active {
        builder
    } else {
        builder.disable_javascript()
    }
}

#[cfg(all(test, windows))]
mod smoke;

#[tauri::command]
pub(crate) async fn open_browser(
    window: tauri::WebviewWindow,
    address: String,
    active: bool,
    width: u16,
) -> Result<(), String> {
    if !matches!(window.label(), "main" | "portable") || !matches!(width, 390 | 768 | 1120) {
        return Err("Open the preview from the main conversation.".into());
    }
    let url=destination(&address,active).ok_or("Use a plain HTTPS documentation link or http://127.0.0.1:port without a query or fragment. Scripts require a local preview.")?;
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(windows)]
        let host = app.state::<crate::Harness>();
        #[cfg(windows)]
        let _operation = host
            .operating(true)
            .map_err(|_| "Wait until the workspace is ready.")?;
        open(app.clone(), url, active, width)
    })
    .await
    .map_err(|_| "Preview interrupted.".to_owned())?
}

pub(crate) fn close(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.destroy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_interactivity_requires_a_specific_port_and_origin() {
        for value in [
            "http://127.0.0.1:3000",
            "http://localhost:8000/a",
            "http://[::1]:8888",
        ] {
            let u = destination(value, true).unwrap();
            assert!(permits(&u, &u.join("/step?test=1").unwrap(), true));
            assert!(!permits(
                &u,
                &Url::parse("http://127.0.0.1:4123/").unwrap(),
                true
            ));
            assert!(!permits(
                &u,
                &Url::parse("https://docs.example.com").unwrap(),
                true
            ));
        }
    }
    #[test]
    fn documentation_is_scriptless_and_stays_on_origin() {
        let value = "https://docs.example.com/guide";
        let page = destination(value, false).unwrap();
        assert!(destination(value, true).is_none());
        assert!(permits(&page, &page.join("index").unwrap(), false));
        for other in [
            "file:///tmp/file",
            "https://user@example.com",
            "https://tauri.localhost",
            "http://ipc.localhost",
            "https://127.0.0.1",
            "http://localhost:18765",
            "https://docs.example.com:8090",
            "https://example.com/?key=x",
            "https://docs.example.com#fragment",
            "http://127.1:3000",
            "https://example.com\n",
            "http://localhost",
        ] {
            assert!(destination(other, false).is_none());
        }
    }
}
