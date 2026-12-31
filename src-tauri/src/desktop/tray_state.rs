//! A tray mark describes the last notification batch, never project content.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Mark {
    Blocked,
    Ready,
    Update,
}

pub(super) fn mark(counts: &Value) -> Option<Mark> {
    if n(counts, "blocked") > 0 {
        Some(Mark::Blocked)
    } else if n(counts, "appUpdate") > 0 {
        Some(Mark::Update)
    } else if n(counts, "ready") > 0 {
        Some(Mark::Ready)
    } else {
        None
    }
}

pub(super) fn badge(kind: Mark) -> Option<tauri::image::Image<'static>> {
    let mut icon = image::load_from_memory(include_bytes!("../../icons/64x64.png"))
        .ok()?
        .to_rgba8();
    let color = match kind {
        Mark::Blocked => [255, 190, 122, 255],
        Mark::Ready => [155, 224, 191, 255],
        Mark::Update => [169, 203, 252, 255],
    };
    for (x, y, pixel) in icon.enumerate_pixels_mut() {
        let (dx, dy) = (x as i32 - 47, y as i32 - 47);
        let radius = dx * dx + dy * dy;
        if radius > 256 {
            continue;
        }
        let symbol = match kind {
            Mark::Blocked => dx.abs() <= 2 && ((-9..=1).contains(&dy) || (5..=9).contains(&dy)),
            Mark::Ready => (-9..=8).contains(&dx) && (dy - (5 - (dx + 3).abs())).abs() <= 3,
            Mark::Update => {
                (dx.abs() <= 2 && (-7..=8).contains(&dy))
                    || (dx.abs() <= 8 && (dy - dx.abs() + 7).abs() <= 2)
            }
        };
        *pixel = image::Rgba(if radius >= 196 || symbol {
            [18, 24, 32, 255]
        } else {
            color
        });
    }
    Some(tauri::image::Image::new_owned(icon.into_raw(), 64, 64))
}

pub(super) fn clear(app: &AppHandle) {
    if let Some(tray) = app.tray_by_id("extension") {
        if let Some(icon) = app.default_window_icon() {
            let _ = tray.set_icon(Some(icon.clone()));
        }
        let _ = tray.set_tooltip(Some("Agent Harness Desktop"));
    }
}

#[test]
fn installer_frames_match_the_desktop_sizes_and_preserve_alpha() {
    let ico = include_bytes!("../../icons/icon.ico");
    let frames = [16usize, 20, 24, 32, 48, 64, 128, 256];
    assert_eq!(&ico[..6], &[0, 0, 1, 0, frames.len() as u8, 0]);
    for (index, size) in frames.into_iter().enumerate() {
        let frame = &ico[6 + index * 16..][..16];
        assert_eq!(&frame[..2], &[size as u8, size as u8]);
        let offset = u32::from_le_bytes(frame[12..].try_into().unwrap()) as usize;
        let length = u32::from_le_bytes(frame[8..12].try_into().unwrap()) as usize;
        let png = &ico[offset..offset + length];
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("icons")
            .join(format!("{size}x{size}.png"));
        assert!(std::fs::read(path).unwrap().as_slice() == png);
        let icon = image::load_from_memory(png).unwrap().to_rgba8();
        assert_eq!(icon.dimensions(), (size as u32, size as u32));
        assert_eq!(icon.get_pixel(0, 0).0[3], 0);
        assert!(icon.pixels().any(|p| p.0[3] == 255));
    }
}

#[test]
fn tray_marks_prioritize_blocked_and_use_distinct_shapes() {
    assert_eq!(
        mark(&json!({"ready":2,"appUpdate":1,"blocked":1})),
        Some(Mark::Blocked)
    );
    assert_eq!(mark(&json!({"ready":2,"appUpdate":1})), Some(Mark::Update));
    assert_eq!(mark(&json!({"ready":2})), Some(Mark::Ready));
    assert_eq!(mark(&json!({})), None);
    let masks = [Mark::Blocked, Mark::Update, Mark::Ready].map(|kind| {
        let icon = badge(kind).unwrap();
        assert_eq!((icon.width(), icon.height()), (64, 64));
        icon.rgba()
            .chunks_exact(4)
            .map(|p| p == [18, 24, 32, 255])
            .collect::<Vec<_>>()
    });
    assert!(masks[0] != masks[1] && masks[0] != masks[2] && masks[1] != masks[2]);
}
