// End-to-end pipeline tests driven by a gameplay recording instead of the
// live game window: extract frames with ffmpeg, then run the same code the
// app runs live (menu detection, grid finding, recogniser, journal OCR).
//
// The fixture is a recording of the Item Stash screen (2560x1440), expected
// at ../hunger.mp4 relative to this crate (override with HUNGER_VIDEO).
// ffmpeg is taken from $FFMPEG or PATH. When either fixture is unavailable
// the tests print why and pass, so plain `cargo test` stays green on
// machines without the recording; run with --nocapture to see the skip
// reason and the per-frame diagnostics.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use hunger_overlay_native::{
    journal::{self, OcrLine},
    keep::MarkerKinds,
    live_capture::{LiveBadgeConfig, LiveCapture},
    vision::{
        grid::find_cells,
        icon_index::IconIndex,
        image::{to_gray, Frame},
        recognise::Recogniser,
        screen::menu_open,
    },
};

const FRAME_TIMES: [u32; 5] = [1, 5, 10, 15, 20];

fn video_path() -> PathBuf {
    if let Ok(path) = std::env::var("HUNGER_VIDEO") {
        return PathBuf::from(path);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("hunger.mp4")
}

fn ffmpeg_path() -> PathBuf {
    std::env::var_os("FFMPEG").map_or_else(|| PathBuf::from("ffmpeg"), PathBuf::from)
}

/// (video, ffmpeg) if both are usable; otherwise explains the skip.
fn fixtures() -> Option<(PathBuf, PathBuf)> {
    let video = video_path();
    if !video.exists() {
        eprintln!(
            "skipping video tests: {} not found (set HUNGER_VIDEO)",
            video.display()
        );
        return None;
    }
    let ffmpeg = ffmpeg_path();
    let probe = Command::new(&ffmpeg).arg("-version").output();
    match probe {
        Ok(output) if output.status.success() => Some((video, ffmpeg)),
        _ => {
            eprintln!(
                "skipping video tests: ffmpeg at {} not runnable (set FFMPEG)",
                ffmpeg.display()
            );
            None
        }
    }
}

fn frame_png(video: &Path, ffmpeg: &Path, secs: u32) -> Option<PathBuf> {
    let dir = std::env::temp_dir().join("hunger-overlay-video-frames");
    fs::create_dir_all(&dir).ok()?;
    let out = dir.join(format!("frame-{secs}.png"));
    if out.exists() {
        return Some(out);
    }
    // Tests run in parallel and extract the same frames: write to a
    // per-process temp file and rename into place, so readers never see a
    // partially written PNG.
    let tmp = dir.join(format!("frame-{secs}.{}.tmp.png", std::process::id()));
    let status = Command::new(ffmpeg)
        .args(["-y", "-v", "error", "-ss", &secs.to_string(), "-i"])
        .arg(video)
        .args(["-frames:v", "1"])
        .arg(&tmp)
        .status()
        .ok()?;
    if !status.success() {
        let _ = fs::remove_file(&tmp);
        return None;
    }
    match fs::rename(&tmp, &out) {
        Ok(()) => Some(out),
        Err(_) => {
            // Another thread published it first (rename cannot replace on
            // Windows); use theirs if complete.
            let _ = fs::remove_file(&tmp);
            out.exists().then_some(out)
        }
    }
}

fn load_rgba(path: &Path) -> (Vec<u8>, u32, u32) {
    let img = image::open(path)
        .expect("extracted frame should decode")
        .to_rgba8();
    let (width, height) = img.dimensions();
    (img.into_raw(), width, height)
}

fn stash_frames() -> Vec<(u32, PathBuf, Vec<u8>, u32, u32)> {
    let Some((video, ffmpeg)) = fixtures() else {
        return Vec::new();
    };
    let mut frames = Vec::new();
    for secs in FRAME_TIMES {
        let Some(png) = frame_png(&video, &ffmpeg, secs) else {
            eprintln!("skipping: ffmpeg failed to extract frame at {secs}s");
            return Vec::new();
        };
        let (data, width, height) = load_rgba(&png);
        frames.push((secs, png, data, width, height));
    }
    frames
}

#[test]
fn stash_frames_report_menu_open() {
    for (secs, _, data, width, height) in stash_frames() {
        let frame = Frame::new(&data, width as usize, height as usize);
        let result = menu_open(&frame);
        eprintln!(
            "t={secs}s menu_open={} sides={:?}",
            result.open, result.sides
        );
        assert!(
            result.open,
            "stash screen at {secs}s should be detected as open"
        );
    }

    // Negative control: a blank frame must not look like an open menu.
    let blank = vec![0u8; 2560 * 1440 * 4];
    let frame = Frame::new(&blank, 2560, 1440);
    assert!(
        !menu_open(&frame).open,
        "blank frame must not be detected as open"
    );
}

#[test]
fn stash_frames_yield_grid_cells() {
    for (secs, _, data, width, height) in stash_frames() {
        let frame = Frame::new(&data, width as usize, height as usize);
        let gray = to_gray(&frame);
        let cells = find_cells(&frame, Some(&gray));
        eprintln!("t={secs}s cells={}", cells.len());
        // Observed on this recording: 117-128 cells per frame.
        assert!(
            cells.len() >= 80,
            "expected a full stash grid at {secs}s, found {}",
            cells.len()
        );
        for cell in &cells {
            assert!(cell.x + cell.w <= width as usize && cell.y + cell.h <= height as usize);
            assert!(
                cell.w >= 16 && cell.h >= 16,
                "implausibly small cell {cell:?}"
            );
        }
    }
}

#[test]
fn recogniser_runs_on_video_frame_with_empty_icon_index() {
    // This repo ships no data/icon-index.json, so classification must degrade
    // gracefully (no recognised items, no panic) rather than crash.
    let Some((secs, _, data, width, height)) = stash_frames().into_iter().next() else {
        return;
    };
    let frame = Frame::new(&data, width as usize, height as usize);
    let index = IconIndex::default();
    let mut recogniser = Recogniser::new(600);
    let result = recogniser.recognise(&frame, &index, false, true, None);
    eprintln!(
        "t={secs}s recogniser open={} cells={} stats={:?}",
        result.open,
        result.cells.len(),
        recogniser.take_stats()
    );
    assert!(result.open);
    assert!(!result.cells.is_empty());
    assert!(
        result.cells.iter().all(|c| c.items.is_empty()),
        "empty icon index must not produce item matches"
    );
}

#[test]
fn journal_list_image_preparation_from_video_frame() {
    let Some((secs, _, data, width, height)) = stash_frames().into_iter().next() else {
        return;
    };
    let prepared = journal::prepare_list_image(&data, width, height)
        .expect("2560x1440 frame should yield a journal list image");
    // list_box at 1440p is 640x1180, scaled to OCR_HEIGHT=2880 (x2).
    assert_eq!(prepared.width(), 1280, "t={secs}s");
    assert_eq!(prepared.height(), 2360, "t={secs}s");
}

/// Live replay: `LiveCapture::start_video` spawns ffmpeg, the supervisor
/// recognises frames, and a marker frame gets published — the same path the
/// app hits with `HUNGER_VIDEO_REPLAY` set. Uses a minimal empty icon index
/// (this repo ships no data files), so badges stay empty but publishing at
/// native frame size is asserted.
#[test]
fn video_replay_publishes_marker_frames() {
    let Some((video, ffmpeg)) = fixtures() else {
        return;
    };
    std::env::set_var("FFMPEG", &ffmpeg);

    let dir =
        std::env::temp_dir().join(format!("hunger-overlay-video-live-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("temp data dir");
    // Minimal valid encoded index (version 1, n = vision::matching::N = 20).
    fs::write(
        dir.join("icon-index.json"),
        r#"{"version":1,"n":20,"icons":[]}"#,
    )
    .expect("write icon index");

    let mut live = LiveCapture::start_video(video, dir.clone());
    live.set_config(LiveBadgeConfig {
        badges: std::collections::BTreeMap::new(),
        kinds: MarkerKinds::default(),
        ..Default::default()
    });
    live.enable();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
    let mut seen = None;
    while std::time::Instant::now() < deadline {
        if let Some(status) = Some(live.status()) {
            eprintln!("live status: {:?}", status.message);
        }
        if let Some(frame) = live.visible_frame() {
            seen = Some(frame);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    let status = live.status();
    let preview = live.latest_preview();

    // Playback controls: pause freezes the position, seek jumps to the target.
    live.set_video_paused(true);
    assert!(live.video_playback().paused);
    std::thread::sleep(std::time::Duration::from_millis(600));
    let paused_position = live.video_playback().position_secs;
    std::thread::sleep(std::time::Duration::from_millis(600));
    let later_position = live.video_playback().position_secs;
    assert!(
        later_position <= paused_position + 0.05,
        "paused replay must not advance ({paused_position} -> {later_position})"
    );
    live.seek_video(5.0);
    std::thread::sleep(std::time::Duration::from_millis(800));
    let sought = live.video_playback().position_secs;
    assert!(
        sought >= 5.0,
        "seek should move position to ~5s, got {sought}"
    );

    live.disable();
    let _ = fs::remove_dir_all(&dir);

    let frame = seen.expect("video replay should publish a marker frame within 90s");
    eprintln!(
        "published frame {}x{} status={:?}",
        frame.width, frame.height, status.message
    );
    assert_eq!((frame.width, frame.height), (2560, 1440));
    assert!(frame.badges.is_empty(), "empty icon index yields no badges");

    // The in-app video preview is fed from the same processed frame.
    let preview = preview.expect("video replay should expose a preview snapshot");
    assert_eq!(
        (preview.frame.width, preview.frame.height),
        (2560, 1440),
        "preview frame at native replay size"
    );
    assert!(
        preview.cells.len() >= 80,
        "preview should carry the recognised grid ({} cells)",
        preview.cells.len()
    );
}

#[cfg(windows)]
#[test]
fn ocr_reads_stash_labels_and_rejects_journal_heading() {
    let frames = stash_frames();
    let Some((secs, png, _, _, _)) = frames.into_iter().next() else {
        return;
    };
    let lines: Vec<OcrLine> = match hunger_overlay_native::ocr::ocr_png(&png) {
        Ok(lines) => lines,
        Err(error) => {
            eprintln!("skipping OCR assertions: {error}");
            return;
        }
    };
    eprintln!("t={secs}s OCR lines: {}", lines.len());
    for line in &lines {
        eprintln!(
            "  {:?} @({},{}) {}x{}",
            line.text, line.x, line.y, line.w, line.h
        );
    }
    // On this recording OCR reads both headings exactly; 0.8 leaves room for
    // minor OCR noise while still catching a broken OCR/prep pipeline.
    for expected in ["ITEM STASH", "INVENTORY", "BACK"] {
        let found = lines
            .iter()
            .any(|l| journal::similarity(&l.text, expected) >= 0.8);
        assert!(found, "OCR should read {expected} at {secs}s");
    }
    // The stash screen is not the Journal: heading detection must say so,
    // which is what stops a journal sync from misreading this screen.
    assert_eq!(journal::journal_heading(&lines), None);
}
