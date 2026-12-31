//! One local phrase. No online Windows dictation, shell, transcript log or audio file.
use super::{Harness, Reply, State, ipc};
use anyhow::{Result, ensure};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Globalization::{LCIDToLocaleName, LocaleNameToLCID},
        Media::Speech::*,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize,
        },
    },
    core::{HSTRING, IUnknown, Interface, PCWSTR, PWSTR, w},
};

type Active = Mutex<Option<(uuid::Uuid, Arc<AtomicBool>)>>;
static ACTIVE: Active = Mutex::new(None);
const WAIT: &str = "Finish the current dictation first.";
const LIMIT: Duration = Duration::from_secs(30);

struct Session<'a> {
    registry: &'a Active,
    stopped: Arc<AtomicBool>,
    started: Instant,
}
impl<'a> Session<'a> {
    fn enter(registry: &'a Active, id: uuid::Uuid) -> Reply<Self> {
        let mut active = registry.lock().map_err(|_| WAIT)?;
        if active.is_some() {
            return Err(WAIT.into());
        }
        let stopped = Arc::new(AtomicBool::new(false));
        *active = Some((id, stopped.clone()));
        Ok(Self {
            registry,
            stopped,
            started: Instant::now(),
        })
    }

    fn running(&self) -> bool {
        !self.stopped.load(Ordering::Acquire) && self.started.elapsed() < LIMIT
    }
}
impl Drop for Session<'_> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.registry.lock() {
            *slot = None;
        }
    }
}
fn stop(registry: &Active, id: uuid::Uuid) {
    if let Ok(slot) = registry.lock()
        && let Some((owner, stopped)) = &*slot
        && id == *owner
    {
        stopped.store(true, Ordering::Release);
    }
}

fn valid_language(name: &str) -> bool {
    (2..=40).contains(&name.len())
        && name
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|v| v.is_ascii_alphanumeric()))
}

// WebView language, Windows region and the installed desktop recognizer can
// all differ. Read only stock token identifiers. No audio or COM activation.
fn desktop_languages() -> Vec<String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS},
        System::Registry::*,
    };
    let mut languages = Vec::new();
    let mut key = null_mut();
    let base = w!(r"SOFTWARE\Microsoft\Speech\Recognizers\Tokens");
    // SAFETY: fixed registry location and bounded UTF-16 output buffers.
    // The only opened handle is read-only and is closed before returning.
    unsafe {
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            base.as_ptr(),
            0,
            KEY_ENUMERATE_SUB_KEYS,
            &mut key,
        ) != ERROR_SUCCESS
        {
            return languages;
        }
        for index in 0..128 {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            match RegEnumKeyExW(
                key,
                index,
                name.as_mut_ptr(),
                &mut len,
                null(),
                null_mut(),
                null_mut(),
                null_mut(),
            ) {
                ERROR_NO_MORE_ITEMS => break,
                ERROR_SUCCESS => (),
                _ => continue,
            }
            let id = String::from_utf16_lossy(&name[..len as usize]);
            let Some(number) = id
                .strip_prefix("MS-")
                .and_then(|n| n.strip_suffix("-80-DESK"))
                .and_then(|n| n.parse::<u16>().ok())
            else {
                continue;
            };
            let mut locale = [0u16; 85];
            let count = LCIDToLocaleName(u32::from(number), Some(&mut locale), 0);
            if count > 1 {
                let tag = String::from_utf16_lossy(&locale[..count as usize - 1]);
                if valid_language(&tag) && !languages.contains(&tag) {
                    languages.push(tag);
                }
            }
        }
        RegCloseKey(key);
    }
    languages.sort();
    languages
}

fn match_language(requested: &str, installed: &[String]) -> Option<String> {
    if let Some(tag) = installed.iter().find(|s| s.eq_ignore_ascii_case(requested)) {
        return Some(tag.clone());
    }
    let base = requested.split('-').next()?;
    let mut same = installed.iter().filter(|s| {
        s.split('-')
            .next()
            .is_some_and(|part| part.eq_ignore_ascii_case(base))
    });
    let first = same.next()?;
    same.next().is_none().then(|| first.clone())
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: created only after this thread initialized COM successfully.
        unsafe { CoUninitialize() };
    }
}

fn listen(lang: &str, allowed: impl Fn() -> bool) -> Result<Option<String>> {
    ensure!(valid_language(lang) && allowed());
    // SAFETY: only stock SAPI in-process classes, on one COM thread. Select
    // the Microsoft desktop token in the machine hive, never a user's
    // configured default recognizer. Missing language support fails closed.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _apartment = Apartment;
        let locale = LocaleNameToLCID(&HSTRING::from(lang), 0);
        ensure!((1..=0xffff).contains(&locale));
        let id = HSTRING::from(format!(
            r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Speech\Recognizers\Tokens\MS-{locale}-80-DESK"
        ));
        let token: ISpObjectToken = CoCreateInstance(&SpObjectToken, None, CLSCTX_INPROC_SERVER)?;
        token.SetId(PCWSTR::null(), &id, false)?;
        let mut microsoft = Default::default();
        token.MatchesAttributes(w!("Vendor=Microsoft"), &mut microsoft)?;
        ensure!(microsoft.as_bool());
        let engine: ISpRecognizer =
            CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_INPROC_SERVER)?;
        engine.SetRecognizer(&token)?;
        engine.SetRecoState(SPRST_INACTIVE)?;
        let mic: ISpMMSysAudio = CoCreateInstance(&SpMMAudioIn, None, CLSCTX_INPROC_SERVER)?;
        mic.SetDeviceId(u32::MAX)?; // WAVE_MAPPER, the default recording device
        ensure!(allowed());
        engine.SetInput(&mic, true)?;
        let context = engine.CreateRecoContext()?;
        context.SetNotifyWin32Event()?;
        // SAPI's SPFEI macro includes both reserved flag-check bits.
        let interest =
            (1u64 << SPEI_RESERVED1.0) | (1u64 << SPEI_RESERVED2.0) | (1u64 << SPEI_RECOGNITION.0);
        context.SetInterest(interest, interest)?;
        let grammar = context.CreateGrammar(1)?;
        grammar.LoadDictation(PCWSTR::null(), SPLO_STATIC)?;
        ensure!(allowed());
        grammar.SetDictationState(SPRS_ACTIVE)?;
        engine.SetRecoState(SPRST_ACTIVE)?;
        let result = phrase(&context, allowed);
        let _ = grammar.SetDictationState(SPRS_INACTIVE);
        let _ = engine.SetRecoState(SPRST_INACTIVE_WITH_PURGE);
        result
    }
}

fn phrase(context: &ISpRecoContext, allowed: impl Fn() -> bool) -> Result<Option<String>> {
    while allowed() {
        let mut event = SPEVENT::default();
        let mut count = 0;
        // SAFETY: one initialized event slot. GetEvents transfers ownership of
        // the result reference. GetText returns a COM-allocated UTF-16 string.
        unsafe {
            context.WaitForNotifyEvent(100)?;
            context.GetEvents(1, &mut event, &mut count)?;
            if count == 0 {
                continue;
            }
            ensure!(event._bitfield >> 16 == SPET_LPARAM_IS_OBJECT.0 && event.lParam.0 != 0);
            let object = IUnknown::from_raw(event.lParam.0 as *mut _);
            ensure!(event._bitfield & 0xffff == SPEI_RECOGNITION.0);
            let result: ISpRecoResult = object.cast()?;
            let mut ptr = PWSTR::null();
            result.GetText(0, SPPR_ALL_ELEMENTS.0 as u32, true, &mut ptr, None)?;
            ensure!(!ptr.is_null());
            let value = ptr.to_string();
            CoTaskMemFree(Some(ptr.0.cast()));
            return Ok(Some(value?));
        }
    }
    Ok(None)
}

fn capture(
    allowed: impl Fn() -> bool,
    consent: impl FnOnce() -> bool,
    read: impl FnOnce() -> Result<Option<String>>,
) -> Reply<Option<String>> {
    if !allowed() || !consent() || !allowed() {
        return Ok(None);
    }
    let result = read();
    if !allowed() {
        return Ok(None);
    }
    let text = result
        .map_err(|_| "Check your microphone and installed Microsoft desktop speech language.")?;
    Ok(text.filter(|t| {
        !t.trim().is_empty() && t.encode_utf16().count() <= 8000 && !t.chars().any(char::is_control)
    }))
}

#[tauri::command]
pub(crate) async fn windows_dictation(
    window: tauri::WebviewWindow,
    h: State<'_, Harness>,
    session: String,
    language: String,
) -> Reply<Option<String>> {
    if window.label() != "main" || !valid_language(&language) {
        return Err("Choose a speech language in the main window.".into());
    }
    let task = Session::enter(&ACTIVE, uuid::Uuid::parse_str(&session).map_err(|_| WAIT)?)?;
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ipc(&h, true)?;
        let allowed = || task.running() && window.is_visible().unwrap_or(false)
            && !window.is_minimized().unwrap_or(true);
        let installed = desktop_languages();
        let language = match_language(&language, &installed).ok_or_else(|| {
            if installed.is_empty() {
                "No supported Windows desktop speech language is installed.".to_owned()
            } else {
                format!("Choose an installed Windows speech language. Available options include {}.",installed.iter().take(8).cloned().collect::<Vec<_>>().join(", "))
            }
        })?;
        capture(allowed, || {
            rfd::MessageDialog::new()
                .set_title("Use your microphone for one phrase?")
                .set_description(format!("Windows desktop speech recognition ({language}) will listen locally for up to 30 seconds. Harness saves no audio. Check the transcript before adding it to your draft. Use Stop listening to discard it."))
                .set_buttons(rfd::MessageButtons::YesNo)
                .show() == rfd::MessageDialogResult::Yes
        }, || listen(&language, allowed))
    }).await.map_err(|_| "Dictation interrupted.".to_owned())?
}

#[tauri::command]
pub(crate) fn stop_dictation(window: tauri::WebviewWindow, session: String) {
    if window.label() == "main"
        && let Ok(id) = uuid::Uuid::parse_str(&session)
    {
        stop(&ACTIVE, id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regional_selection_needs_an_exact_or_unambiguous_desktop_language() {
        let installed = ["en-US".into(), "en-GB".into(), "fr-FR".into()];
        assert_eq!(
            match_language("en-us", &installed).as_deref(),
            Some("en-US")
        );
        assert_eq!(match_language("en-CA", &installed), None);
        assert_eq!(
            match_language("en-CA", &installed[..1]).as_deref(),
            Some("en-US")
        );
        assert_eq!(
            match_language("fr-CA", &installed).as_deref(),
            Some("fr-FR")
        );
        assert_eq!(match_language("de-DE", &installed), None);
        assert_eq!(match_language("en-US", &[]), None);
    }

    #[test]
    #[ignore = "Explicit local speech inventory check without microphone access"]
    fn installed_desktop_recognizers_resolve_without_recording() -> Result<()> {
        let languages = desktop_languages();
        ensure!(!languages.is_empty());
        for language in &languages {
            ensure!(valid_language(language));
            // SAFETY: a valid locale identifier from the Windows locale API.
            let locale = unsafe { LocaleNameToLCID(&HSTRING::from(language), 0) };
            ensure!((1..=0xffff).contains(&locale));
            ensure!(match_language(language, &languages).as_ref() == Some(language));
        }
        Ok(())
    }
    #[test]
    fn no_capture_without_visible_consent_and_bounded_session() {
        assert_eq!(capture(|| true, || false, || panic!()).unwrap(), None);
        assert_eq!(capture(|| false, || panic!(), || panic!()).unwrap(), None);
        let registry = Mutex::new(None);
        let owner = uuid::Uuid::new_v4();
        let mut task = Session::enter(&registry, owner).unwrap();
        assert!(Session::enter(&registry, uuid::Uuid::new_v4()).is_err());
        stop(&registry, uuid::Uuid::new_v4());
        assert!(task.running());
        task.started -= LIMIT;
        assert!(!task.running());
        drop(task);
        assert!(Session::enter(&registry, owner).is_ok());
    }

    #[test]
    fn cancelled_or_unusable_transcripts_never_reach_the_composer() {
        let registry = Mutex::new(None);
        let owner = uuid::Uuid::new_v4();
        let task = Session::enter(&registry, owner).unwrap();
        let text = capture(
            || task.running(),
            || true,
            || {
                stop(&registry, owner);
                Ok(Some("late".into()))
            },
        )
        .unwrap();
        assert_eq!(text, None);
        for value in ["".to_owned(), "x".repeat(8001), "\0".into()] {
            assert_eq!(capture(|| true, || true, || Ok(Some(value))).unwrap(), None);
        }
        assert_eq!(
            capture(|| true, || true, || Ok(Some("review".to_owned())))
                .unwrap()
                .as_deref(),
            Some("review")
        );
        assert!(
            valid_language("fr-CA") && !valid_language("de-DE\n") && !valid_language("x/other")
        );
    }
}
