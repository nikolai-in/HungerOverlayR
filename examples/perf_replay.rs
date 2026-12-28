// Tracking/performance probe over the gameplay recordings.
//
// Streams HungerStash.mp4 / HungerMaps.mp4 through ffmpeg (raw RGBA pipe)
// into the same recogniser / map tracker the app runs live, and prints
// per-frame diagnostics plus a summary (recognition coverage and
// continuity for items; opened/lost/identify latency and transform jumps
// for maps; median/p95/max timings throughout).
//
// Usage:
//   cargo run --release --example perf_replay -- stash
//   cargo run --release --example perf_replay -- maps
//
// Env knobs: FFMPEG, HUNGER_STASH_VIDEO, HUNGER_MAPS_VIDEO,
// HUNGER_OVERLAY_DATA (else ../HungerOverlay/data, else ./data),
// PERF_FPS (decoded frames per second, default 5), PERF_START (seconds,
// default 0), PERF_DUR (seconds, default whole video),
// PERF_RELAYOUT_EVERY (stash: recogniser frames between full layout
// searches, default 10; 0 = first frame only, 1 = every frame).

use std::{
    collections::BTreeMap,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use hunger_overlay_native::vision::{
    icon_index::load_icon_index,
    image::{downscale_box, Frame},
    map_locate::{prepare_map, PreparedMap},
    map_screen::map_screen_open,
    map_track::{MapTracker, TrackStep},
    recognise::{CellStatus, Recogniser},
};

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
    // WinGet (Gyan.FFmpeg) installs under %LOCALAPPDATA% without always
    // landing on PATH for existing shells.
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let base = Path::new(&local).join("Microsoft\\WinGet\\Packages");
        if let Ok(entries) = std::fs::read_dir(&base) {
            for e in entries.flatten() {
                if e.file_name().to_string_lossy().starts_with("Gyan.FFmpeg") {
                    if let Ok(inner) = std::fs::read_dir(e.path()) {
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

fn data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("HUNGER_OVERLAY_DATA") {
        return PathBuf::from(d);
    }
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let sibling = manifest.join("..\\HungerOverlay\\data");
    if hunger_overlay_native::db::has_game_data(&sibling) {
        return sibling;
    }
    manifest.join("data")
}

fn video_path(name: &str) -> PathBuf {
    if let Ok(p) = std::env::var(format!("HUNGER_{name}_VIDEO")) {
        return PathBuf::from(p);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(format!("Hunger{name}.mp4"))
}

fn env_f64(k: &str, default: f64) -> f64 {
    std::env::var(k)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn env_usize(k: &str, default: usize) -> usize {
    std::env::var(k)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

struct FrameSource {
    child: Child,
    width: usize,
    height: usize,
}

impl FrameSource {
    fn spawn(video: &Path, fps: f64, start: f64, dur: f64) -> Self {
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
        let mut child = Command::new(ffmpeg_path())
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn ffmpeg");
        // Both recordings are 1920x1080; probe dimensions from the first
        // frame would need a pre-pass, so take them from ffprobe-less
        // constant and let read_exact fail loudly on mismatch.
        let _ = &mut child;
        Self {
            child,
            width: 1920,
            height: 1080,
        }
    }

    fn next_frame(&mut self) -> Option<Vec<u8>> {
        let size = self.width * self.height * 4;
        let mut buf = vec![0u8; size];
        let mut stdout = self.child.stdout.take()?;
        let got = stdout.read_exact(&mut buf).is_ok();
        self.child.stdout = Some(stdout);
        got.then_some(buf)
    }
}

impl Drop for FrameSource {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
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

fn load_prepared_maps(data_dir: &Path) -> BTreeMap<String, PreparedMap> {
    let raw = data_dir.join("maps\\raw");
    let db = hunger_overlay_native::db::Database::load_from_dir(data_dir);
    let data = hunger_overlay_native::quest_markers::load_quest_markers(&raw, data_dir, db.as_ref())
        .expect("quest marker data");
    let images = data_dir.join("images");
    let mut out = BTreeMap::new();
    for m in &data.maps {
        let Some(path) = &m.image else { continue };
        let file = hunger_overlay_native::image_path::image_file(&images, path);
        let Ok(img) = image::open(&file) else {
            eprintln!("warn: cannot open {}", file.display());
            continue;
        };
        let grey = img
            .resize_exact(2048, 2048, image::imageops::FilterType::Triangle)
            .to_luma8();
        out.insert(
            m.slug.clone(),
            prepare_map(grey.as_raw(), 2048, m.w.max(1.0)),
        );
    }
    out
}

fn run_stash() -> Result<(), Box<dyn std::error::Error>> {
    let video = video_path("Stash");
    let dir = data_dir();
    let index = load_icon_index(&dir).expect("icon index (set HUNGER_OVERLAY_DATA)");
    let fps = env_f64("PERF_FPS", 5.0);
    let start = env_f64("PERF_START", 0.0);
    let dur = env_f64("PERF_DUR", 0.0);
    let every = env_usize("PERF_RELAYOUT_EVERY", 10);
    eprintln!(
        "stash: {} icons={} fps={fps} start={start} dur={dur} relayout_every={every}",
        video.display(),
        index.icons.len()
    );
    let mut src = FrameSource::spawn(&video, fps, start, dur);
    let mut recogniser = Recogniser::new(600);
    let wall = Instant::now();
    let (mut n, mut opens) = (0usize, 0usize);
    let mut durations: Vec<f64> = Vec::new();
    let mut recognized_counts: Vec<f64> = Vec::new();
    let mut continuity: Vec<f64> = Vec::new();
    let mut pending_total = 0usize;
    let mut cell_total = 0usize;
    let (mut tot_matched, mut tot_reused, mut tot_waited) = (0usize, 0usize, 0usize);
    let mut prev: Vec<(String, i32, i32)> = Vec::new();
    let mut longest_gap = 0usize;
    let mut gap = 0usize;
    while let Some(data) = src.next_frame() {
        let t = start + n as f64 / fps;
        let frame = Frame::new(&data, src.width, src.height);
        let relayout = n == 0 || (every > 0 && n % every == 0);
        let t0 = Instant::now();
        let result = recogniser.recognise(&frame, &index, false, relayout, None);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        durations.push(ms);
        let stats = recogniser.take_stats();
        tot_matched += stats.matched;
        tot_reused += stats.reused;
        tot_waited += stats.waited;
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
        let pending = result
            .cells
            .iter()
            .filter(|c| c.status == CellStatus::Pending)
            .count();
        pending_total += pending;
        cell_total += result.cells.len();
        if result.open {
            opens += 1;
            recognized_counts_push(&mut recognized_counts, recognized.len());
            if !prev.is_empty() && !recognized.is_empty() {
                let kept = prev
                    .iter()
                    .filter(|(p, x, y)| {
                        recognized.iter().any(|(q, qx, qy)| {
                            p == q && (x - qx).abs() <= 32 && (y - qy).abs() <= 32
                        })
                    })
                    .count();
                continuity.push(kept as f64 / prev.len() as f64);
            }
            // Gap: open menu but almost nothing recognised.
            if recognized.len() < 10 {
                gap += 1;
                longest_gap = longest_gap.max(gap);
            } else {
                gap = 0;
            }
        } else {
            gap = 0;
        }
        eprintln!(
            "t={t:.1} open={} cells={} recog={} pending={pending} relayout={relayout} ms={ms:.1} (m{} r{} w{})",
            result.open,
            result.cells.len(),
            recognized.len(),
            stats.matched,
            stats.reused,
            stats.waited
        );
        prev = recognized;
        n += 1;
    }
    println!("=== STASH SUMMARY ===");
    println!(
        "frames={n} open={opens} wall={:.1}s",
        wall.elapsed().as_secs_f64()
    );
    println!(
        "recognise ms: median={:.1} p95={:.1} max={:.1}",
        median(&durations),
        pct(durations.clone(), 95.0),
        durations.iter().copied().fold(0.0f64, f64::max)
    );
    println!(
        "recognised/frame: median={:.0} min={:.0}",
        median(&recognized_counts),
        recognized_counts
            .iter()
            .copied()
            .fold(f64::INFINITY, f64::min)
    );
    println!(
        "continuity(prev->curr same item <=32px): median={:.2} min={:.2} frames={}",
        median(&continuity),
        continuity.iter().copied().fold(f64::INFINITY, f64::min),
        continuity.len()
    );
    println!(
        "pending share={:.2}% longest_gap_frames={longest_gap} stats matched={tot_matched} reused={tot_reused} waited={tot_waited}",
        if cell_total > 0 { pending_total as f64 * 100.0 / cell_total as f64 } else { 0.0 }
    );
    Ok(())
}

fn recognized_counts_push(v: &mut Vec<f64>, n: usize) {
    v.push(n as f64);
}

fn run_maps() -> Result<(), Box<dyn std::error::Error>> {
    let video = video_path("Maps");
    let dir = data_dir();
    let maps = load_prepared_maps(&dir);
    let fps = env_f64("PERF_FPS", 5.0);
    let start = env_f64("PERF_START", 0.0);
    let dur = env_f64("PERF_DUR", 0.0);
    eprintln!(
        "maps: {} prepared={} fps={fps} start={start} dur={dur}",
        video.display(),
        maps.len()
    );
    let mut src = FrameSource::spawn(&video, fps, start, dur);
    let mut tracker = MapTracker::default();
    let wall = Instant::now();
    let mut durations: Vec<f64> = Vec::new();
    let mut downscale_total = Duration::ZERO;
    let mut n = 0usize;
    let mut help_open = 0usize;
    let mut open_ok = 0usize;
    let mut lost_while_open = 0usize;
    let mut first_help_t: Option<f64> = None;
    let mut first_open_t: Option<f64> = None;
    let mut first_open_ms = 0.0f64;
    let mut prev_open: Option<(String, f64, f64, f64)> = None; // slug, s, ox, oy (full-res)
    let mut max_jump = 0.0f64;
    let mut max_jump_t = 0.0f64;
    let mut transitions: Vec<String> = Vec::new();
    let mut last_state = String::new();
    while let Some(data) = src.next_frame() {
        let t = start + n as f64 / fps;
        let t_ds = Instant::now();
        let (small, sw, sh) = downscale_box(&data, src.width, src.height, 540);
        downscale_total += t_ds.elapsed();
        let scale_x = src.width as f64 / sw.max(1) as f64;
        let scale_y = src.height as f64 / sh.max(1) as f64;
        let frame = Frame::new(&small, sw, sh);
        let truth = map_screen_open(&frame).open;
        if truth {
            help_open += 1;
            if first_help_t.is_none() {
                first_help_t = Some(t);
            }
        }
        let t0 = Instant::now();
        let step = tracker.step(&frame, &maps);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        durations.push(ms);
        let (state, slug, score) = match &step {
            TrackStep::Closed => ("closed".to_string(), String::new(), -1.0),
            TrackStep::Lost { slug } => {
                ("lost".to_string(), slug.clone().unwrap_or_default(), -1.0)
            }
            TrackStep::Open { slug, transform } => {
                ("open".to_string(), slug.clone(), transform.score)
            }
        };
        if truth {
            match &step {
                TrackStep::Open { .. } => open_ok += 1,
                _ => lost_while_open += 1,
            }
        }
        if let TrackStep::Open { slug, transform } = &step {
            if first_open_t.is_none() {
                first_open_t = Some(t);
                first_open_ms = ms;
            }
            let cur = (
                slug.clone(),
                transform.s * scale_y,
                transform.ox * scale_x,
                transform.oy * scale_y,
            );
            if let Some(prev) = &prev_open {
                if prev.0 == cur.0 {
                    let jump = (cur.2 - prev.2).hypot(cur.3 - prev.3);
                    if jump > max_jump {
                        max_jump = jump;
                        max_jump_t = t;
                    }
                }
            }
            prev_open = Some(cur);
        } else {
            prev_open = None;
        }
        let state_key = format!("{state}:{slug}");
        if state_key != last_state {
            transitions.push(format!("t={t:.1} {state_key} score={score:.2} ms={ms:.1}"));
            last_state = state_key;
        }
        eprintln!(
            "t={t:.1} truth_open={truth} step={state} slug={slug} score={score:.2} ms={ms:.1}"
        );
        n += 1;
    }
    println!("=== MAPS SUMMARY ===");
    println!("frames={n} wall={:.1}s", wall.elapsed().as_secs_f64());
    println!(
        "step ms: median={:.1} p95={:.1} max={:.1} (identify frame {:.1} ms); downscale total {:.2}s",
        median(&durations),
        pct(durations.clone(), 95.0),
        durations.iter().copied().fold(0.0f64, f64::max),
        first_open_ms,
        downscale_total.as_secs_f64()
    );
    println!(
        "help_open_frames={help_open} open_ok={open_ok} lost_while_open={lost_while_open} ({:.1}% placed)",
        if help_open > 0 {
            open_ok as f64 * 100.0 / help_open as f64
        } else {
            0.0
        }
    );
    println!(
        "first_help_t={:?} first_open_t={:?} latency_s={:?} max_jump_fullres_px={max_jump:.1} at t={max_jump_t:.1}",
        first_help_t,
        first_open_t,
        match (first_help_t, first_open_t) {
            (Some(a), Some(b)) => Some(b - a),
            _ => None,
        }
    );
    println!("transitions:");
    for tr in &transitions {
        println!("  {tr}");
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mode = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "stash".to_string());
    match mode.as_str() {
        "stash" => run_stash(),
        "maps" => run_maps(),
        _other => {
            eprintln!("usage: perf_replay <stash|maps>");
            std::process::exit(2);
        }
    }
}
