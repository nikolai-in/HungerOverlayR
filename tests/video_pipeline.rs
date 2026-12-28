// End-to-end pipeline tests driven by gameplay recordings instead of the
// live game window: extract frames with ffmpeg, then run the same code the
// app runs live (menu detection, grid finding, item recogniser, map
// tracker, journal OCR).
//
// Fixtures (expected next to this crate's directory):
// - ../HungerStash.mp4  (1920x1080, stash screen; overrides: HUNGER_STASH_VIDEO, HUNGER_VIDEO)
// - ../HungerMaps.mp4   (1920x1080, in-game maps; override: HUNGER_MAPS_VIDEO)
// - Game data (icon index + map pictures): $HUNGER_OVERLAY_DATA, else
//   ../HungerOverlay/data (the Electron repo checkout), else ./data.
// ffmpeg is taken from $FFMPEG, PATH, or the WinGet Gyan.FFmpeg install.
// When a fixture is unavailable the tests print why and pass, so plain
// `cargo test` stays green on machines without the recordings; run with
// --nocapture to see skip reasons and per-frame diagnostics.
//
// The heavy tracking/performance tests are #[ignore]d (they stream
// hundreds of frames through the pipelines):
//   cargo test --release --test video_pipeline -- --ignored --nocapture
// `examples/perf_replay.rs` runs the same analyses standalone.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use hunger_overlay_native::{
    journal::{self, OcrLine},
    keep::MarkerKinds,
    live_capture::{
        hover_teach::{collect_unknowns, hover_ocr_teach_at_cursor},
        LiveBadgeConfig, LiveCapture, OwnedFrame,
    },
    vision::{
        grid::find_cells,
        icon_index::{augment_learned, load_icon_index, IconIndex, LearnStore},
        image::{downscale_box, to_gray, Frame},
        map_locate::{identify_map, prepare_frame, prepare_map, PreparedMap},
        map_screen::map_screen_open,
        map_track::{MapTracker, TrackStep},
        matching::icon_box,
        recognise::{CellStatus, Recogniser},
        screen::menu_open,
    },
};

const FRAME_TIMES: [u32; 6] = [5, 30, 60, 120, 180, 240];

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn stash_video() -> PathBuf {
    if let Ok(p) = std::env::var("HUNGER_STASH_VIDEO").or_else(|_| std::env::var("HUNGER_VIDEO")) {
        return PathBuf::from(p);
    }
    manifest_dir().join("..").join("HungerStash.mp4")
}

fn maps_video() -> PathBuf {
    if let Ok(p) = std::env::var("HUNGER_MAPS_VIDEO") {
        return PathBuf::from(p);
    }
    manifest_dir().join("..").join("HungerMaps.mp4")
}

fn ffmpeg_path() -> PathBuf {
    if let Some(p) = std::env::var_os("FFMPEG") {
        return PathBuf::from(p);
    }
    if Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return PathBuf::from("ffmpeg");
    }
    // WinGet (Gyan.FFmpeg) often isn't on PATH for existing shells.
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let base = Path::new(&local).join("Microsoft\\WinGet\\Packages");
        if let Ok(entries) = fs::read_dir(&base) {
            for e in entries.flatten() {
                if e.file_name().to_string_lossy().starts_with("Gyan.FFmpeg") {
                    if let Ok(inner) = fs::read_dir(e.path()) {
                        for v in inner.flatten() {
                            let exe = v.path().join("bin\\ffmpeg.exe");
                            if exe.exists() {
                                return exe;
                            }
                        }
                    }
                }
            }
        }
    }
    PathBuf::from("ffmpeg")
}

/// (video, ffmpeg) for the stash recording if both are usable.
fn fixtures() -> Option<(PathBuf, PathBuf)> {
    usable(&stash_video(), "stash")
}

/// (video, ffmpeg) for the maps recording if both are usable.
fn maps_fixtures() -> Option<(PathBuf, PathBuf)> {
    usable(&maps_video(), "maps")
}

fn usable(video: &Path, label: &str) -> Option<(PathBuf, PathBuf)> {
    if !video.exists() {
        eprintln!(
            "skipping {label} video tests: {} not found (set HUNGER_{}_VIDEO)",
            video.display(),
            label.to_uppercase()
        );
        return None;
    }
    let ffmpeg = ffmpeg_path();
    let probe = Command::new(&ffmpeg).arg("-version").output();
    match probe {
        Ok(output) if output.status.success() => Some((video.to_path_buf(), ffmpeg)),
        _ => {
            eprintln!(
                "skipping {label} video tests: ffmpeg at {} not runnable (set FFMPEG)",
                ffmpeg.display()
            );
            None
        }
    }
}

/// Game-data dir with db.json/items.json + icon index + map pictures, if available.
fn data_dir() -> Option<PathBuf> {
    if let Ok(d) = std::env::var("HUNGER_OVERLAY_DATA") {
        let p = PathBuf::from(d);
        if hunger_overlay_native::db::has_game_data(&p) {
            return Some(p);
        }
    }
    let sibling = manifest_dir().join("..").join("HungerOverlay").join("data");
    if hunger_overlay_native::db::has_game_data(&sibling) {
        return Some(sibling);
    }
    let local = manifest_dir().join("data");
    hunger_overlay_native::db::has_game_data(&local).then_some(local)
}

fn frame_png(video: &Path, ffmpeg: &Path, secs: u32) -> Option<PathBuf> {
    let stem = video
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video".to_string());
    let dir = std::env::temp_dir().join("hunger-overlay-video-frames");
    fs::create_dir_all(&dir).ok()?;
    let out = dir.join(format!("{stem}-{secs}.png"));
    if out.exists() {
        return Some(out);
    }
    // Tests run in parallel and extract the same frames: write to a
    // per-process temp file and rename into place, so readers never see a
    // partially written PNG.
    let tmp = dir.join(format!("{stem}-{secs}.{}.tmp.png", std::process::id()));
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

/// One frame of `video` at `secs`, or None when fixtures are unavailable.
fn one_frame(video: &Path, ffmpeg: &Path, secs: u32) -> Option<(Vec<u8>, u32, u32)> {
    frame_png(video, ffmpeg, secs).map(|p| load_rgba(&p))
}

/// Prepared grey map pictures (2048px), replicating live_capture::load_maps.
fn load_prepared_maps(dir: &Path) -> BTreeMap<String, PreparedMap> {
    let raw = dir.join("maps").join("raw");
    let db = hunger_overlay_native::db::Database::load_from_dir(dir);
    let data = hunger_overlay_native::quest_markers::load_quest_markers(&raw, dir, db.as_ref())
        .expect("quest marker data should load");
    let images = dir.join("images");
    // Decode/resize/integrate in parallel like production load_maps
    // (serial 4096px WebP work is ~25s in a debug test run).
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for m in &data.maps {
            let Some(path) = &m.image else { continue };
            let file = hunger_overlay_native::image_path::image_file(&images, path);
            let slug = m.slug.clone();
            let site_side = m.w.max(1.0);
            handles.push(scope.spawn(move || {
                let img = image::open(&file).ok()?;
                let grey = img
                    .resize_exact(2048, 2048, image::imageops::FilterType::Triangle)
                    .to_luma8();
                Some((slug, prepare_map(grey.as_raw(), 2048, site_side)))
            }));
        }
        handles
            .into_iter()
            .filter_map(|h| h.join().ok().flatten())
            .collect()
    })
}

fn pct(mut v: Vec<f64>, p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let i = ((v.len() as f64 - 1.0) * p / 100.0).round() as usize;
    v[i.min(v.len() - 1)]
}

fn median(v: &[f64]) -> f64 {
    pct(v.to_vec(), 50.0)
}

/// Streams raw RGBA frames from `video` (ffmpeg pipe) for the heavy tests.
struct FrameStream {
    child: Child,
    width: usize,
    height: usize,
}

impl FrameStream {
    fn spawn(
        video: &Path,
        ffmpeg: &Path,
        fps: f64,
        start: f64,
        dur: f64,
        w: usize,
        h: usize,
    ) -> Self {
        let mut args: Vec<String> = vec!["-v".into(), "error".into()];
        if start > 0.0 {
            args.push("-ss".into());
            args.push(format!("{start:.3}"));
        }
        args.push("-i".into());
        args.push(video.display().to_string());
        if dur > 0.0 {
            args.push("-t".into());
            args.push(format!("{dur:.3}"));
        }
        args.push("-vf".into());
        args.push(format!("fps={fps}"));
        args.push("-f".into());
        args.push("rawvideo".into());
        args.push("-pix_fmt".into());
        args.push("rgba".into());
        args.push("pipe:1".into());
        let child = Command::new(ffmpeg)
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn ffmpeg");
        Self {
            child,
            width: w,
            height: h,
        }
    }

    fn next_frame(&mut self) -> Option<Vec<u8>> {
        let size = self.width * self.height * 4;
        let mut buf = vec![0u8; size];
        let mut stdout = self.child.stdout.take()?;
        let ok = stdout.read_exact(&mut buf).is_ok();
        self.child.stdout = Some(stdout);
        ok.then_some(buf)
    }
}

impl Drop for FrameStream {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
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
    let blank = vec![0u8; 1920 * 1080 * 4];
    let frame = Frame::new(&blank, 1920, 1080);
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
        // Observed on the 1080p recording: 116-129 cells on the full
        // General Storage grid; t=240s is the Weapon Storage tab
        // (26/30 slots), which legitimately yields 67.
        assert!(
            cells.len() >= 60,
            "expected a stash grid at {secs}s, found {}",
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
    // With an empty icon index, classification must degrade gracefully
    // (no recognized items, no panic) rather than crash.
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

/// With the real icon index, a settled stash frame recognises most items.
/// Calibrated on HungerStash.mp4 (t=20s is settled browsing): ~75 of ~125
/// cells recognized, dozens of distinct items.
#[test]
fn stash_frame_recognises_items_with_real_index() {
    let Some(dir) = data_dir() else {
        eprintln!("skipping: no game data dir (set HUNGER_OVERLAY_DATA)");
        return;
    };
    let Some((video, ffmpeg)) = fixtures() else {
        return;
    };
    let Some(index) = load_icon_index(&dir) else {
        eprintln!("skipping: no icon index in {}", dir.display());
        return;
    };
    let Some((data, width, height)) = one_frame(&video, &ffmpeg, 20) else {
        return;
    };
    let frame = Frame::new(&data, width as usize, height as usize);
    let mut recogniser = Recogniser::new(600);
    let t0 = Instant::now();
    let result = recogniser.recognise(&frame, &index, false, true, None);
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    let recognized: Vec<_> = result
        .cells
        .iter()
        .filter(|c| matches!(c.status, CellStatus::Item | CellStatus::Shared))
        .collect();
    let unique: HashSet<&str> = recognized
        .iter()
        .filter_map(|c| c.items.first())
        .map(|i| i.path.as_str())
        .collect();
    eprintln!(
        "t=20s cells={} recognized={} unique_items={} recognise_ms={ms:.1} stats={:?}",
        result.cells.len(),
        recognized.len(),
        unique.len(),
        recogniser.take_stats()
    );
    assert!(result.open);
    assert!(
        recognized.len() >= 50,
        "settled stash frame should recognise most items, got {}",
        recognized.len()
    );
    assert!(
        unique.len() >= 25,
        "expected dozens of distinct items, got {}",
        unique.len()
    );
}

/// Teach loop: a wide weapon cell is Unknown with the stock index
/// (weapons are excluded upstream because their site picture is a 3D
/// render). Cropping it via icon_box, teaching the crop as an item, and
/// augmenting the index makes the same cell recognise as that item.
#[test]
fn taught_weapon_icon_becomes_recognised() {
    let Some(dir) = data_dir() else {
        eprintln!("skipping: no game data dir (set HUNGER_OVERLAY_DATA)");
        return;
    };
    let Some((video, ffmpeg)) = fixtures() else {
        return;
    };
    let Some(mut index) = load_icon_index(&dir) else {
        eprintln!("skipping: no icon index in {}", dir.display());
        return;
    };
    // t=240s: Weapon Storage tab (wide slots with long weapons).
    let Some((data, width, height)) = one_frame(&video, &ffmpeg, 240) else {
        return;
    };
    let frame = Frame::new(&data, width as usize, height as usize);
    let cells = find_cells(&frame, None);
    let Some(target) = cells.iter().copied().find(|c| c.wide) else {
        panic!("expected wide weapon cells at 240s");
    };
    let same_cell = |c: &hunger_overlay_native::vision::recognise::RecognisedCell| {
        c.cell.x == target.x && c.cell.y == target.y && c.cell.w == target.w && c.cell.h == target.h
    };
    {
        let mut recogniser = Recogniser::new(600);
        let result = recogniser.recognise(&frame, &index, false, true, None);
        let cell = result
            .cells
            .iter()
            .find(|c| same_cell(c))
            .expect("target cell");
        eprintln!("baseline wide cell {:?} status={:?}", target, cell.status);
        // Older stock indexes excluded weapon slots (site pictures are
        // 3D renders), so the baseline was Unknown. Indexes rebuilt
        // from a game dump may already contain them, so only require
        // a definite status here; the teach-loop assertion below
        // (taught crop recognised as the labelled item) is the check
        // that matters.
        assert!(
            matches!(
                cell.status,
                CellStatus::Unknown | CellStatus::Item | CellStatus::Shared
            ),
            "baseline wide cell status should be definite, got {:?}",
            cell.status
        );
    }

    // Crop the cell's icon box exactly as the supervisor's collector does.
    let b = icon_box(target, 0.0, 0.0, 1.0);
    let s = b.s.round() as u32;
    let (x0, y0) = (b.x.round() as u32, b.y.round() as u32);
    let img = image::DynamicImage::ImageRgba8(
        image::ImageBuffer::from_raw(width, height, data.clone()).unwrap(),
    );
    let crop = img.crop_imm(x0, y0, s, s);
    let mut png = Vec::new();
    crop.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let temp = std::env::temp_dir().join(format!("hunger-teach-test-{unique}"));
    let mut store = LearnStore::new(&temp);
    let file = store.add_unknown(&png).expect("crop collected to inbox");
    store.label(&file, "/items/auster").expect("label crop");

    augment_learned(&mut index, &temp);
    let mut recogniser = Recogniser::new(600);
    let result = recogniser.recognise(&frame, &index, false, true, None);
    let cell = result
        .cells
        .iter()
        .find(|c| same_cell(c))
        .expect("target cell");
    eprintln!(
        "taught wide cell status={:?} score={:.3} margin={:.3} items={:?}",
        cell.status,
        cell.score,
        cell.margin,
        cell.items
            .iter()
            .map(|i| i.path.as_str())
            .collect::<Vec<_>>()
    );
    assert!(
        matches!(cell.status, CellStatus::Item | CellStatus::Shared),
        "taught weapon cell should be accepted, got {:?}",
        cell.status
    );
    assert_eq!(
        cell.items.first().map(|i| i.path.as_str()),
        Some("/items/auster")
    );
    let _ = fs::remove_dir_all(&temp);
}

#[test]
fn journal_list_image_preparation_from_video_frame() {
    let Some((secs, _, data, width, height)) = stash_frames().into_iter().next() else {
        return;
    };
    let prepared = journal::prepare_list_image(&data, width, height)
        .expect("1080p frame should yield a journal list image");
    // list_box scaled so the frame height maps to OCR_HEIGHT=2880.
    let b = journal::list_box(width, height);
    let scale = 2880.0 / height.max(1) as f64;
    assert_eq!(
        prepared.width(),
        ((b.width as f64 * scale).round() as u32).max(1),
        "t={secs}s"
    );
    assert_eq!(
        prepared.height(),
        ((b.height as f64 * scale).round() as u32).max(1),
        "t={secs}s"
    );
}

/// The recording's three in-game maps identify at their default/zoomed
/// views; the world "Select Location" screen must not look like an
/// in-game map (help box absent).
#[test]
fn maps_frames_identify_default_views() {
    let Some(dir) = data_dir() else {
        eprintln!("skipping: no game data dir (set HUNGER_OVERLAY_DATA)");
        return;
    };
    let Some((video, ffmpeg)) = maps_fixtures() else {
        return;
    };
    let maps = load_prepared_maps(&dir);
    assert!(
        maps.len() >= 3,
        "expected the location maps prepared, got {}",
        maps.len()
    );
    // (timestamp, expected slug): Sarlat default view, Sombre deeply
    // zoomed, Jacques default view — from HungerMaps.mp4.
    for (secs, expected) in [
        (5u32, "sarlat-farm"),
        (45, "sombre-forest"),
        (65, "jacques-bridge"),
    ] {
        let Some((data, width, height)) = one_frame(&video, &ffmpeg, secs) else {
            return;
        };
        let (small, sw, sh) = downscale_box(&data, width as usize, height as usize, 540);
        let frame = Frame::new(&small, sw, sh);
        assert!(
            map_screen_open(&frame).open,
            "in-game map should be detected open at {secs}s"
        );
        let prepared = prepare_frame(&frame);
        let t0 = Instant::now();
        let found = identify_map(&prepared, &maps, 0.75);
        eprintln!(
            "t={secs}s identify={:?} ms={:.1}",
            found.as_ref().map(|(s, t)| (s.clone(), t.score)),
            t0.elapsed().as_secs_f64() * 1000.0
        );
        let (slug, transform) = found.unwrap_or_else(|| panic!("no map identified at {secs}s"));
        assert_eq!(slug, expected, "at {secs}s");
        assert!(
            transform.score >= 0.8,
            "identify score at {secs}s too low: {}",
            transform.score
        );
    }
    // Negative control: t=30s is the world map ("Select Location").
    let Some((data, width, height)) = one_frame(&video, &ffmpeg, 30) else {
        return;
    };
    let (small, sw, sh) = downscale_box(&data, width as usize, height as usize, 540);
    let frame = Frame::new(&small, sw, sh);
    assert!(
        !map_screen_open(&frame).open,
        "world map at 30s must not pass the in-game help-box check"
    );
}

/// The tracker keeps Jacques' Bridge placed across a pan: two frames a
/// few seconds apart both place, on the same map, at different offsets.
#[test]
fn map_tracker_follows_jacques_pan() {
    let Some(dir) = data_dir() else {
        eprintln!("skipping: no game data dir (set HUNGER_OVERLAY_DATA)");
        return;
    };
    let Some((video, ffmpeg)) = maps_fixtures() else {
        return;
    };
    let maps = load_prepared_maps(&dir);
    let mut tracker = MapTracker::default();
    let mut transforms = Vec::new();
    for secs in [61u32, 69] {
        let Some((data, width, height)) = one_frame(&video, &ffmpeg, secs) else {
            return;
        };
        let (small, sw, sh) = downscale_box(&data, width as usize, height as usize, 540);
        let frame = Frame::new(&small, sw, sh);
        match tracker.step(&frame, &maps) {
            TrackStep::Open { slug, transform } => {
                assert_eq!(slug, "jacques-bridge", "at {secs}s");
                assert!(
                    transform.score >= 0.75,
                    "at {secs}s score={}",
                    transform.score
                );
                transforms.push(transform);
            }
            other => panic!("expected Open at {secs}s, got {other:?}"),
        }
    }
    // Pan between the frames must show up in the offset (540p px, x2 for
    // full-res equivalents in the message only).
    let d = (transforms[1].ox - transforms[0].ox).hypot(transforms[1].oy - transforms[0].oy);
    eprintln!("pan offset delta (540p px) = {d:.1}");
    assert!(
        d > 5.0,
        "expected the pan to move the transform, delta={d:.1}"
    );
}

/// Live replay: `LiveCapture::start_video` spawns ffmpeg, the supervisor
/// recognises frames, and a marker frame gets published — the same path the
/// app hits with `HUNGER_VIDEO_REPLAY` set. Uses a minimal empty icon index
/// (so badges stay empty), asserting publishing at the recording's size.
#[test]
fn video_replay_publishes_marker_frames() {
    let Some((video, ffmpeg)) = fixtures() else {
        return;
    };
    std::env::set_var("FFMPEG", &ffmpeg);
    let Some((_, _, _, width, height)) = stash_frames().into_iter().next() else {
        return;
    };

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

    let deadline = Instant::now() + Duration::from_secs(90);
    let mut seen = None;
    while Instant::now() < deadline {
        if let Some(frame) = live.visible_frame() {
            seen = Some(frame);
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let status = live.status();
    let preview = live.latest_preview();

    // Playback controls: pause freezes the position, seek jumps to the target.
    live.set_video_paused(true);
    assert!(live.video_playback().paused);
    std::thread::sleep(Duration::from_millis(600));
    let paused_position = live.video_playback().position_secs;
    std::thread::sleep(Duration::from_millis(600));
    let later_position = live.video_playback().position_secs;
    assert!(
        later_position <= paused_position + 0.05,
        "paused replay must not advance ({paused_position} -> {later_position})"
    );
    live.seek_video(5.0);
    std::thread::sleep(Duration::from_millis(800));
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
    assert_eq!(
        (frame.width as u32, frame.height as u32),
        (width, height),
        "published at the recording's native size"
    );
    assert!(frame.badges.is_empty(), "empty icon index yields no badges");

    // The in-app video preview is fed from the same processed frame.
    let preview = preview.expect("video replay should expose a preview snapshot");
    assert_eq!(
        (preview.frame.width as u32, preview.frame.height as u32),
        (width, height),
        "preview frame at native replay size"
    );
    assert!(
        preview.cells.len() >= 80,
        "preview should carry the recognized grid ({} cells)",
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
    // OCR reads both headings; 0.8 leaves room for minor OCR noise while
    // still catching a broken OCR/prep pipeline.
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

/// The hover-OCR Teach path depends on tooltip text being OCR-legible
/// from a crop: at t=60s the recording shows the "Leather Helmet"
/// tooltip; cropping that box (as the supervisor's tooltip crop would)
/// must OCR-read the item name.
#[cfg(windows)]
#[test]
fn tooltip_crop_ocr_reads_item_name() {
    let Some((video, ffmpeg)) = fixtures() else {
        return;
    };
    let Some((data, width, height)) = one_frame(&video, &ffmpeg, 60) else {
        return;
    };
    let img = image::DynamicImage::ImageRgba8(
        image::ImageBuffer::from_raw(width, height, data).expect("frame buffer"),
    );
    // Tooltip box in the 1920x1080 frame (left of the grid, below the
    // hovered Leather Helmet cell).
    let crop = img.crop_imm(160, 670, 540, 300);
    let path = std::env::temp_dir().join(format!("hunger-tooltip-test-{}.png", std::process::id()));
    if crop.save(&path).is_err() {
        return;
    }
    let lines = match hunger_overlay_native::ocr::ocr_png(&path) {
        Ok(lines) => lines,
        Err(error) => {
            eprintln!("skipping tooltip OCR assertions: {error}");
            let _ = fs::remove_file(&path);
            return;
        }
    };
    let _ = fs::remove_file(&path);
    eprintln!(
        "tooltip OCR lines: {:?}",
        lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>()
    );
    let found = lines
        .iter()
        .any(|l| journal::similarity(&l.text, "Leather Helmet") >= 0.8);
    assert!(found, "tooltip crop should OCR-read the item name");

    // The hover pipeline's title matcher resolves the read name to the
    // item path (when game data is available).
    if let Some(dir) = data_dir() {
        if let Some(db) = hunger_overlay_native::db::Database::load_from_dir(&dir) {
            let titles: Vec<(String, String)> = db
                .records
                .iter()
                .filter(|r| r.section == "items" || r.section == "gathering")
                .map(|r| (r.title.clone(), r.path()))
                .collect();
            assert_eq!(
                hunger_overlay_native::live_capture::best_title_match(&lines, &titles).as_deref(),
                Some("/items/leather-helmet")
            );
        }
    }
}

/// Wide (2-slot) weapon hover: at t=250s the recording shows the
/// "Short Sword" tooltip beside its wide cell (723,373). The production
/// cell-anchored tooltip crop must OCR-read and resolve the path —
/// cursor-anchored crops missed the name on wide cells.
#[cfg(windows)]
#[test]
fn weapon_tooltip_cell_anchored_crop_resolves_short_sword() {
    let Some(dir) = data_dir() else {
        eprintln!("skipping: no game data dir (set HUNGER_OVERLAY_DATA)");
        return;
    };
    let Some((video, ffmpeg)) = fixtures() else {
        return;
    };
    let Some((data, width, height)) = one_frame(&video, &ffmpeg, 250) else {
        return;
    };
    let cell = hunger_overlay_native::vision::grid::Cell {
        x: 723,
        y: 373,
        w: 162,
        h: 77,
        wide: true,
    };
    let Some((x0, y0, w, h)) = hunger_overlay_native::live_capture::tooltip_rect_for_cell(
        width as usize,
        height as usize,
        &cell,
    ) else {
        panic!("no tooltip rect for weapon cell");
    };
    let img = image::DynamicImage::ImageRgba8(
        image::ImageBuffer::from_raw(width, height, data).expect("frame buffer"),
    );
    let crop = img.crop_imm(x0, y0, w, h);
    let path =
        std::env::temp_dir().join(format!("hunger-weapon-tooltip-{}.png", std::process::id()));
    if crop.save(&path).is_err() {
        return;
    }
    let lines = match hunger_overlay_native::ocr::ocr_png(&path) {
        Ok(lines) => lines,
        Err(error) => {
            eprintln!("skipping weapon tooltip OCR assertions: {error}");
            let _ = fs::remove_file(&path);
            return;
        }
    };
    let _ = fs::remove_file(&path);
    let Some(db) = hunger_overlay_native::db::Database::load_from_dir(&dir) else {
        return;
    };
    let titles: Vec<(String, String)> = db
        .records
        .iter()
        .filter(|r| r.section == "items" || r.section == "gathering")
        .map(|r| (r.title.clone(), r.path()))
        .collect();
    eprintln!(
        "weapon tooltip OCR lines: {:?}",
        lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>()
    );
    assert_eq!(
        hunger_overlay_native::live_capture::best_title_match(&lines, &titles).as_deref(),
        Some("/items/short-sword"),
        "cell-anchored tooltip crop must resolve the hovered weapon"
    );
}

/// Auto-teach end to end on the Weapon Storage hover tour (t≈248):
/// the Longsword cell is Unknown to the recogniser, its tooltip reads
/// exact twice, the read parks as pending (no resting crop in the
/// inbox yet), steady collection on a later resting frame (cursor
/// gone) applies it, and after an index reload the same cell is
/// recognised as the Longsword from its unhighlighted crop.
#[cfg(windows)]
#[test]
fn hover_teach_pending_labels_resting_longsword() {
    let Some(dir) = data_dir() else {
        eprintln!("skipping: no game data dir (set HUNGER_OVERLAY_DATA)");
        return;
    };
    let Some((video, ffmpeg)) = fixtures() else {
        return;
    };
    // Isolated data dir: shipped index + titles, fresh LearnStore.
    let tmp = std::env::temp_dir().join(format!(
        "hunger-teach-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&tmp).unwrap();
    for f in ["icon-index.json", "db.json", "items.json"] {
        let src = dir.join(f);
        if src.exists() {
            fs::copy(&src, tmp.join(f)).unwrap();
        }
    }
    let Some(mut index) = load_icon_index(&tmp) else {
        eprintln!("skipping: no icon index in {}", tmp.display());
        let _ = fs::remove_dir_all(&tmp);
        return;
    };
    augment_learned(&mut index, &tmp);
    let mut index_opt = Some(index);
    let mut recogniser: Option<Recogniser> = None;
    let mut learn = LearnStore::new(&tmp);
    let mut item_titles: Option<Vec<(String, String)>> = None;
    let mut attempted: HashMap<String, Instant> = HashMap::new();
    let mut last_ocr: Option<Instant> = None;
    let mut reads: HashMap<String, (String, Instant)> = HashMap::new();
    let mut pending = Vec::new();

    // Hover frames: at t=248 the cursor has just landed and the
    // tooltip may not have rendered in the seek-extracted frame yet;
    // by t=249 it reads Louisville. Either weapon parking as an exact
    // pending teach proves the hover side.
    let mut hover_cell = None;
    for secs in [248u32, 249] {
        let Some(png) = frame_png(&video, &ffmpeg, secs) else {
            continue;
        };
        let (rgba, w, h) = load_rgba(&png);
        let owned = Arc::new(OwnedFrame {
            width: w as usize,
            height: h as usize,
            data: rgba.clone(),
        });
        let frame = Frame::new(&rgba, w as usize, h as usize);
        recogniser = Some(Recogniser::new(600));
        let result = recogniser
            .as_mut()
            .unwrap()
            .recognise(&frame, index_opt.as_ref().unwrap(), true, true, None);
        let Some(cell) = result.cells.iter().find(|c| {
            c.cell.wide
                && matches!(c.status, CellStatus::Unknown | CellStatus::Pending)
                && c.cell.x <= 299
                && 299 < c.cell.x + c.cell.w
                && c.cell.y <= 246
                && 246 < c.cell.y + c.cell.h
        }) else {
            continue;
        };
        hover_cell = Some(cell.cell);
        let cursor = (
            (cell.cell.x + cell.cell.w / 2) as f32,
            (cell.cell.y + cell.cell.h / 2) as f32,
        );
        // Two confirmed hover reads (stability rule), >800ms apart.
        for _ in 0..2 {
            hover_ocr_teach_at_cursor(
                &mut learn,
                &mut attempted,
                &mut last_ocr,
                &mut reads,
                &mut pending,
                &mut item_titles,
                &mut index_opt,
                &mut recogniser,
                &tmp,
                cursor,
                Instant::now(),
                &owned,
                &result.cells,
            );
            std::thread::sleep(Duration::from_millis(900));
        }
    }
    let Some(hover_cell) = hover_cell else {
        eprintln!("skipping: hovered wide weapon cell not Unknown at t=248/249");
        let _ = fs::remove_dir_all(&tmp);
        return;
    };
    let pending_paths: HashSet<String> = pending.iter().map(|p| p.path.clone()).collect();
    assert!(
        pending_paths.contains("/items/longsword")
            || pending_paths.contains("/items/louisville"),
        "exact hover reads must park a pending teach, got {pending:?}"
    );
    assert!(pending.iter().any(|p| p.exact));

    // Resting frame (cursor moved away): steady collection applies
    // the pending read to the unhighlighted resting crop.
    let Some(rest_png) = frame_png(&video, &ffmpeg, 251) else {
        eprintln!("skipping: no frame at t=251");
        let _ = fs::remove_dir_all(&tmp);
        return;
    };
    let (rest_rgba, rw, rh) = load_rgba(&rest_png);
    let rest_owned = OwnedFrame {
        width: rw as usize,
        height: rh as usize,
        data: rest_rgba.clone(),
    };
    let rest_frame = Frame::new(&rest_rgba, rw as usize, rh as usize);
    let mut rest_recogniser = Recogniser::new(600);
    let rest_result = rest_recogniser.recognise(
        &rest_frame,
        index_opt.as_ref().unwrap(),
        true,
        true,
        None,
    );
    let rest_cell = rest_result
        .cells
        .iter()
        .find(|c| {
            c.cell.wide
                && c.cell.x <= 299
                && 299 < c.cell.x + c.cell.w
                && c.cell.y <= 246
                && 246 < c.cell.y + c.cell.h
        })
        .map(|c| c.cell)
        .or(Some(hover_cell));
    let mut seen: HashMap<String, u8> = HashMap::new();
    let mut taught: Vec<String> = Vec::new();
    for _ in 0..3 {
        taught = collect_unknowns(
            &mut learn,
            &mut seen,
            &mut pending,
            None,
            &rest_owned,
            &rest_result.cells,
        );
    }
    let applied: Vec<String> = taught
        .iter()
        .filter(|p| pending_paths.contains(*p))
        .cloned()
        .collect();
    assert!(
        !applied.is_empty(),
        "steady resting collection must auto-label a parked pending read, taught={taught:?} pending={pending_paths:?}"
    );

    // Reload like the supervisor does, then the resting cell must
    // recognise as the taught item without any hover.
    let mut idx = load_icon_index(&tmp).expect("reload index");
    augment_learned(&mut idx, &tmp);
    let mut recogniser2 = Recogniser::new(600);
    let after = recogniser2.recognise(&rest_frame, &idx, true, true, None);
    let recognised = after.cells.iter().find(|c| {
        rest_cell.is_some_and(|rc| c.cell.x == rc.x && c.cell.y == rc.y)
            && matches!(c.status, CellStatus::Item | CellStatus::Shared)
            && c.items
                .first()
                .is_some_and(|i| applied.contains(&i.path))
    });
    assert!(
        recognised.is_some(),
        "taught item {applied:?} must recognise resting after auto-teach"
    );
    let _ = fs::remove_dir_all(&tmp);
}

/// Heavy: sequential item tracking over the settled-browsing (10-30s) and
/// continuous-scroll (195-220s) segments of HungerStash.mp4 at 5 fps.
/// Recogniser policy mirrors the live driver's cadence: full relayout
/// every 3rd frame while scrolling would be production's job, so here we
/// relayout every 10th frame settled / every 3rd in the scroll segment
/// via the same Recogniser entry points. Asserts recognition stability,
/// recovery after scroll bursts, and prints classify timings.
#[test]
#[ignore = "heavy video tracking/performance test; run: cargo test --release --test video_pipeline -- --ignored --nocapture"]
fn stash_tracking_continuity_and_performance() {
    let Some(dir) = data_dir() else {
        eprintln!("skipping: no game data dir (set HUNGER_OVERLAY_DATA)");
        return;
    };
    let Some((video, ffmpeg)) = fixtures() else {
        return;
    };
    let Some(index) = load_icon_index(&dir) else {
        eprintln!("skipping: no icon index in {}", dir.display());
        return;
    };
    // Native dims from one extracted frame (stream assumes them).
    let Some((_, w, h)) = one_frame(&video, &ffmpeg, 10) else {
        return;
    };
    let (mut recogniser, mut durations, mut recognized_counts, mut continuity) =
        (Recogniser::new(600), Vec::new(), Vec::new(), Vec::new());
    let mut prev: Vec<(String, i32, i32)> = Vec::new();
    let mut pending = 0usize;
    let mut cells_total = 0usize;

    // (start, duration, relayout_every_frames, min_median_recognized, label)
    for (start, dur, every, min_median, label) in [
        (10.0f64, 20.0f64, 10usize, 65.0f64, "settled"),
        (195.0f64, 25.0f64, 3usize, 40.0f64, "scroll"),
    ] {
        let mut src = FrameStream::spawn(&video, &ffmpeg, 5.0, start, dur, w as usize, h as usize);
        let mut seg_recog: Vec<f64> = Vec::new();
        let mut seg_cont: Vec<f64> = Vec::new();
        let mut seg_durations: Vec<f64> = Vec::new();
        let mut n = 0usize;
        while let Some(data) = src.next_frame() {
            let frame = Frame::new(&data, w as usize, h as usize);
            let relayout = n == 0 || n.is_multiple_of(every);
            let t0 = Instant::now();
            let result = recogniser.recognise(&frame, &index, false, relayout, None);
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            seg_durations.push(ms);
            durations.push(ms);
            recogniser.take_stats();
            assert!(result.open, "{label} segment frame {n} should be open");
            pending += result
                .cells
                .iter()
                .filter(|c| c.status == CellStatus::Pending)
                .count();
            cells_total += result.cells.len();
            let recognized: Vec<(String, i32, i32)> = result
                .cells
                .iter()
                .filter(|c| matches!(c.status, CellStatus::Item | CellStatus::Shared))
                .filter_map(|c| {
                    c.items
                        .first()
                        .map(|i| (i.path.clone(), c.cell.x as i32, c.cell.y as i32))
                })
                .collect();
            seg_recog.push(recognized.len() as f64);
            recognized_counts.push(recognized.len() as f64);
            if !prev.is_empty() && !recognized_is_empty(&recognized) {
                let kept = prev
                    .iter()
                    .filter(|(p, x, y)| {
                        recognized.iter().any(|(q, qx, qy)| {
                            p == q && (x - qx).abs() <= 32 && (y - qy).abs() <= 32
                        })
                    })
                    .count();
                let c = kept as f64 / prev.len() as f64;
                seg_cont.push(c);
                continuity.push(c);
            }
            prev = recognized;
            n += 1;
        }
        let med = median(&seg_recog);
        eprintln!(
            "{label}: frames={n} recog median={med:.0} min={:.0} continuity median={:.2} min={:.2} ms median={:.1} p95={:.1} max={:.1}",
            seg_recog.iter().copied().fold(f64::INFINITY, f64::min),
            median(&seg_cont),
            seg_cont.iter().copied().fold(f64::INFINITY, f64::min),
            median(&seg_durations),
            pct(seg_durations.clone(), 95.0),
            seg_durations.iter().copied().fold(0.0f64, f64::max),
        );
        assert!(
            med >= min_median,
            "{label} segment median recognized {med:.0} < {min_median}"
        );
        if label == "scroll" {
            // Recovery: every window of 3 consecutive frames (one relayout
            // cadence) must contain a well-recognized frame.
            for win in seg_recog.windows(3) {
                assert!(
                    win.iter().copied().fold(f64::MIN, f64::max) >= 60.0,
                    "scroll segment: no frame with >=60 recognized in window {win:?}"
                );
            }
        } else {
            let min_cont = seg_cont.iter().copied().fold(f64::INFINITY, f64::min);
            assert!(
                min_cont >= 0.8,
                "settled segment continuity dipped to {min_cont:.2}"
            );
        }
    }
    eprintln!(
        "overall: ms median={:.1} p95={:.1} pending_share={:.2}%",
        median(&durations),
        pct(durations.clone(), 95.0),
        if cells_total > 0 {
            pending as f64 * 100.0 / cells_total as f64
        } else {
            0.0
        }
    );
    // Generous release-calibrated bounds (probe: median ~2ms, p95 ~85ms).
    assert!(median(&durations) < 100.0, "median recognise too slow");
    assert!(pct(durations, 95.0) < 1000.0, "p95 recognise too slow");
    let _ = continuity;
}

fn recognized_is_empty(v: &[(String, i32, i32)]) -> bool {
    v.is_empty()
}

/// Heavy: full HungerMaps.mp4 through the production tracker path
/// (540p box downscale + MapTracker). Asserts identify latency, placed
/// fraction while the help box says open, slug sequence, and stationary
/// transform stability; prints step timings.
#[test]
#[ignore = "heavy video tracking/performance test; run: cargo test --release --test video_pipeline -- --ignored --nocapture"]
fn maps_tracking_continuity_and_performance() {
    let Some(dir) = data_dir() else {
        eprintln!("skipping: no game data dir (set HUNGER_OVERLAY_DATA)");
        return;
    };
    let Some((video, ffmpeg)) = maps_fixtures() else {
        return;
    };
    let maps = load_prepared_maps(&dir);
    let Some((_, w, h)) = one_frame(&video, &ffmpeg, 5) else {
        return;
    };
    let fps = 5.0f64;
    let mut src = FrameStream::spawn(&video, &ffmpeg, fps, 0.0, 0.0, w as usize, h as usize);
    let mut tracker = MapTracker::default();
    let mut durations: Vec<f64> = Vec::new();
    let mut n = 0usize;
    let mut help_open = 0usize;
    let mut placed = 0usize;
    let mut first_help: Option<usize> = None;
    let mut first_open: Option<usize> = None;
    let mut slug_order: Vec<String> = Vec::new();
    let mut prev_open: Option<(String, f64, f64, f64, f64)> = None; // slug, s, ox, oy, ms
    let mut stationary_max_jump = 0.0f64;
    while let Some(data) = src.next_frame() {
        let (small, sw, sh) = downscale_box(&data, w as usize, h as usize, 540);
        let frame = Frame::new(&small, sw, sh);
        let truth = map_screen_open(&frame).open;
        if truth {
            help_open += 1;
            if first_help.is_none() {
                first_help = Some(n);
            }
        }
        let t0 = Instant::now();
        let step = tracker.step(&frame, &maps);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        durations.push(ms);
        match &step {
            TrackStep::Open { slug, transform } => {
                if truth {
                    placed += 1;
                }
                if first_open.is_none() {
                    first_open = Some(n);
                }
                if slug_order.last() != Some(slug) {
                    slug_order.push(slug.clone());
                }
                let scale_x = w as f64 / sw.max(1) as f64;
                let scale_y = h as f64 / sh.max(1) as f64;
                let cur = (
                    slug.clone(),
                    transform.s * scale_y,
                    transform.ox * scale_x,
                    transform.oy * scale_y,
                    ms,
                );
                if let Some(prev) = &prev_open {
                    // Kept-track frames (both steps cheap) must not jump.
                    if prev.0 == cur.0 && prev.4 < 20.0 && ms < 20.0 {
                        let jump = (cur.2 - prev.2).hypot(cur.3 - prev.3);
                        stationary_max_jump = stationary_max_jump.max(jump);
                    }
                }
                prev_open = Some(cur);
            }
            _ => prev_open = None,
        }
        n += 1;
    }
    let frac = if help_open > 0 {
        placed as f64 / help_open as f64
    } else {
        0.0
    };
    let latency_frames = match (first_help, first_open) {
        (Some(a), Some(b)) => b as i32 - a as i32,
        _ => i32::MAX,
    };
    eprintln!(
        "maps: frames={n} help_open={help_open} placed={placed} ({:.1}%) latency_frames={latency_frames} slug_order={slug_order:?} stationary_jump={stationary_max_jump:.1}px ms median={:.1} p95={:.1} max={:.1}",
        frac * 100.0,
        median(&durations),
        pct(durations.clone(), 95.0),
        durations.iter().copied().fold(0.0f64, f64::max),
    );
    assert!(
        n > 300,
        "expected the full recording streamed, got {n} frames"
    );
    assert!(
        latency_frames <= 5,
        "first placement took {latency_frames} frames after the map opened"
    );
    assert!(
        frac >= 0.95,
        "only {:.1}% of help-open frames placed (probe: 99.3%)",
        frac * 100.0
    );
    assert_eq!(
        slug_order,
        vec![
            "sarlat-farm".to_string(),
            "sombre-forest".to_string(),
            "jacques-bridge".to_string()
        ],
        "slug sequence across the recording"
    );
    assert!(
        stationary_max_jump < 10.0,
        "kept-track transform jumped {stationary_max_jump:.1}px while stationary"
    );
    // Generous release-calibrated bounds (probe: median 2ms, p95 143ms).
    assert!(median(&durations) < 100.0, "median map step too slow");
    assert!(pct(durations, 95.0) < 1000.0, "p95 map step too slow");
}
