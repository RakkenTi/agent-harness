use crate::{
    Harness,
    desktop::{Reply, explain},
    store::*,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use tauri::{
    AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder,
    WindowEvent,
};

const ALLOWED: &[&str] = &[
    "activity",
    "history",
    "side",
    "check",
    "usage",
    "files",
    "memory",
    "review",
    "git",
    "terminal",
    "evidence",
    "decisions",
    "board",
    "library",
    "connector",
    "background",
    "publish",
    "commands",
    "game",
];
fn on_screen(rect: [i64; 4], monitors: &[[i64; 4]]) -> bool {
    let [x, y, w, h] = rect;
    if !(250..=16000).contains(&w)
        || !(180..=12000).contains(&h)
        || x.abs_diff(0) > 100000
        || y.abs_diff(0) > 100000
    {
        return false;
    }
    // Require the full top bar and enough room to reach Dock and the resize grip.
    monitors.iter().any(|&[mx, my, mw, mh]| {
        x >= mx - 16 && y >= my - 16 && x + w <= mx + mw + 16 && y + h <= my + mh + 16
    })
}
// Window origins are in virtual desktop coordinates. Preserve the logical
// client size across a DPI change without scaling the physical screen origin.
fn restored_bounds(
    rect: [i64; 4],
    saved_scale: Option<f64>,
    displays: &[([i64; 4], f64)],
) -> Option<[i64; 4]> {
    let [x, y, w, h] = rect;
    if !(250..=16000).contains(&w) || !(180..=12000).contains(&h) {
        return None;
    }
    for &(area, scale) in displays {
        let [left, top, width, height] = area;
        if x < left - 16 || x >= left + width || y < top - 16 || y >= top + height {
            continue;
        }
        let mut next = rect;
        if let Some(old) = saved_scale.filter(|n| (0.5..=8.0).contains(n))
            && (0.5..=8.0).contains(&scale)
            && old != scale
        {
            let logical = |px: i64, min: f64| ((px as f64 / old).max(min) * scale).round() as i64;
            let new_w = logical(w, 360.).min(width - 36);
            let new_h = logical(h, 240.).min(height - 72);
            if (new_w as f64) < 360. * scale || (new_h as f64) < 240. * scale {
                continue;
            }
            next = [
                x.min(left + width - new_w - 24).max(left),
                y.min(top + height - new_h - 56).max(top),
                new_w,
                new_h,
            ];
        }
        if on_screen(next, &[area]) {
            return Some(next);
        }
    }
    None
}
fn open(app: &AppHandle, h: &Harness, name: &str, focus: bool) -> Result<()> {
    ensure!(ALLOWED.contains(&name), "Unknown panel.");
    let label = format!("panel-{name}");
    if let Some(window) = app.get_webview_window(&label) {
        window.show()?;
        if focus {
            window.unminimize()?;
            window.set_focus()?;
        }
        return Ok(());
    }
    let state = h
        .write(|tx| tx.find("windows", &label))?
        .unwrap_or_default();
    let screen = app
        .get_webview_window("main")
        .context("Open the main window first.")?;
    let monitors = screen
        .available_monitors()?
        .into_iter()
        .map(|m| {
            let area = m.work_area();
            (
                [
                    area.position.x as i64,
                    area.position.y as i64,
                    area.size.width as i64,
                    area.size.height as i64,
                ],
                m.scale_factor(),
            )
        })
        .collect::<Vec<_>>();
    let rect = [
        n(&state, "x"),
        n(&state, "y"),
        n(&state, "width"),
        n(&state, "height"),
    ];
    let window =
        WebviewWindowBuilder::new(app, label.clone(), WebviewUrl::App("index.html".into()))
            .title(format!("Agent Harness Desktop · {name}"))
            .inner_size(760., 660.)
            .min_inner_size(360., 240.)
            .focused(focus)
            .visible(false)
            .build()?;
    if let Some(rect) = restored_bounds(rect, state["scale"].as_f64(), &monitors) {
        window.set_position(PhysicalPosition::new(rect[0] as i32, rect[1] as i32))?;
        window.set_size(PhysicalSize::new(rect[2] as u32, rect[3] as u32))?;
    } else {
        if let Some(display) = window.current_monitor()? {
            let area = display.work_area();
            let current = window.inner_size()?;
            let frame = window.outer_size()?;
            let limit = |active: u32, outer: u32, available: u32| {
                active.min(available.saturating_sub(outer.saturating_sub(active) + 36))
            };
            let w = limit(current.width, frame.width, area.size.width);
            let h = limit(current.height, frame.height, area.size.height);
            if w > 0 && h > 0 {
                window.set_size(PhysicalSize::new(w, h))?;
            }
        }
        window.center()?;
    }
    let position = window.outer_position()?;
    let size = window.inner_size()?;
    let scale = window.scale_factor()?;
    h.write(|tx| {
        let mut info = state
            .as_object()
            .cloned()
            .map(Value::Object)
            .unwrap_or_else(|| json!({"id":label,"name":name}));
        info["open"] = json!(true);
        // A move without a resize still needs a complete placement on disk.
        info["x"] = json!(position.x);
        info["y"] = json!(position.y);
        info["scale"] = json!(scale);
        info["width"] = json!(size.width);
        info["height"] = json!(size.height);
        tx.put("windows", &info)
    })?;
    window.show()?;
    if focus {
        window.set_focus()?;
    }
    Ok(())
}
#[tauri::command]
pub async fn detach(window: tauri::WebviewWindow, name: String) -> Reply {
    if window.label() != "main" {
        return Err("Open tools from the main window.".into());
    }
    let app = window.app_handle().clone();
    let h = app.state::<Harness>().inner().clone();
    open(&app, &h, &name, true)
        .map(|_| Value::Null)
        .map_err(explain)
}
pub fn remember(win: &tauri::Window, event: &WindowEvent) {
    let label = win.label();
    if !label.starts_with("panel-") {
        return;
    }
    let Some(h) = win.try_state::<Harness>() else {
        return;
    };
    if !matches!(
        event,
        WindowEvent::Destroyed
            | WindowEvent::Moved(_)
            | WindowEvent::Resized(_)
            | WindowEvent::ScaleFactorChanged { .. }
    ) {
        return;
    }
    let scale = win.scale_factor().ok();
    let _ = h.write(|tx| {
        let Some(mut info) = tx.find("windows", label)? else {
            return Ok(());
        };
        match event {
            // A detached editor can veto Close while it owns unsent work.
            WindowEvent::Destroyed => info["open"] = json!(false),
            WindowEvent::Moved(pos) if pos.x > -30000 && pos.y > -30000 => {
                info["x"] = json!(pos.x);
                info["y"] = json!(pos.y);
            }
            WindowEvent::ScaleFactorChanged {
                scale_factor,
                new_inner_size: size,
                ..
            } if size.width > 100 && size.height > 100 => {
                info["scale"] = json!(scale_factor);
                info["width"] = json!(size.width);
                info["height"] = json!(size.height);
            }
            WindowEvent::Resized(size) if size.width > 100 && size.height > 100 => {
                if let Some(value) = scale {
                    info["scale"] = json!(value);
                }
                info["width"] = json!(size.width);
                info["height"] = json!(size.height);
            }
            _ => return Ok(()),
        }
        tx.put("windows", &info)
    });
}
pub fn hide(app: &AppHandle) {
    for (label, w) in app.webview_windows() {
        if label.starts_with("panel-") {
            let _ = w.hide();
        }
    }
}
pub fn restore(app: &AppHandle) {
    let Some(h) = app.try_state::<Harness>() else {
        return;
    };
    if let Ok(panels) = h.write(|tx| tx.list("windows")) {
        let app = app.clone();
        let h = h.inner().clone();
        std::thread::spawn(move || {
            for panel in panels.iter().filter(|w| yes(w, "open")) {
                if let Err(err) = open(&app, &h, s(panel, "name"), false) {
                    let _ = h.write(|tx| tx.audit(panel, "Panel unavailable", &err.to_string()));
                }
            }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scaled_restoration_preserves_logical_size_and_accessible_controls() {
        let main = ([0, 0, 1920, 1080], 1.);
        let left = ([-2560, -100, 2560, 1440], 1.5);
        let screens = [main, left];
        let rect = [-2300, 40, 800, 600];
        assert_eq!(
            restored_bounds(rect, Some(1.), &screens),
            Some([-2300, 40, 1200, 900])
        );
        assert_eq!(
            restored_bounds([80, 90, 1200, 900], Some(1.5), &screens),
            Some([80, 90, 800, 600])
        );
        assert_eq!(restored_bounds(rect, None, &screens), Some(rect));
        let fitted = restored_bounds([-700, 630, 800, 600], Some(1.), &screens).unwrap();
        assert!(on_screen(fitted, &[left.0]));
        assert_eq!(restored_bounds(rect, Some(1.), &[main]), None);
        assert_eq!(
            restored_bounds([i64::MAX, i64::MIN, 800, 600], Some(1.), &screens),
            None
        );
    }

    #[test]
    fn a_disconnected_display_and_minimized_coordinates_trigger_recentering() {
        let primary = [0, 0, 1920, 1080];
        let left = [-2560, -100, 2560, 1440];
        let panel = [-2300, 40, 980, 830];
        assert!(on_screen(panel, &[primary, left]));
        assert!(!on_screen(panel, &[primary]));
        assert!(!on_screen([-32000, -32000, 1000, 700], &[primary, left]));
        assert!(on_screen([1050, 40, 600, 500], &[primary]));
        assert!(on_screen([-8, -8, 1920, 1041], &[primary]));
        assert!(!on_screen([1680, 100, 720, 490], &[primary]));
        assert!(!on_screen([130, 990, 720, 490], &[primary]));
        assert!(!on_screen([100, 100, 2000, 1300], &[primary]));
    }
}
