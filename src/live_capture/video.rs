// Video-replay source: probe an .mp4 with ffmpeg and forward decoded
// frames to the supervisor like live capture. Split out of
// live_capture.rs.

use super::*;

pub(crate) fn env_f64(name: &str, default: f64) -> f64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

/// Parse `<width>x<height>` from the first `Video:` stream in `ffmpeg -i`
/// output, e.g. `Stream #0:0: Video: hevc ..., 2560x1440, 60 fps, ...`.
pub(crate) fn parse_dimensions(info: &str) -> Option<(u32, u32)> {
    let video = info.split("Video:").nth(1)?;
    let bytes = video.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'x' {
            continue;
        }
        let height_start = i + 1;
        let mut j = height_start;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        let parsed = (|| {
            let width: u32 = video[start..i].parse().ok()?;
            let height: u32 = video[height_start..j].parse().ok()?;
            // Skip codec-tag hex like `0x31637668`: real dimensions are
            // plausible sizes followed by a separator (`, 60 fps` / ` SAR`).
            let separator_ok = matches!(bytes.get(j), Some(b',') | Some(b' '));
            (width >= 16 && height >= 16 && separator_ok).then_some((width, height))
        })();
        if let Some(dimensions) = parsed {
            return Some(dimensions);
        }
        i = j.max(i + 1);
    }
    None
}

/// Parse `Duration: HH:MM:SS.ss` from `ffmpeg -i` output.
pub(crate) fn parse_duration(info: &str) -> Option<f64> {
    let rest = info.split("Duration:").nth(1)?.trim_start();
    let mut parts = rest.split(':');
    let hours: f64 = parts.next()?.trim().parse().ok()?;
    let minutes: f64 = parts.next()?.trim().parse().ok()?;
    let seconds_text: String = parts
        .next()?
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let seconds: f64 = seconds_text.parse().ok()?;
    Some(hours * 3600.0 + minutes * 60.0 + seconds)
}

pub(crate) fn probe_info(ffmpeg: &PathBuf, video_path: &PathBuf) -> Option<(u32, u32, Option<f64>)> {
    use std::process::Stdio;
    let output = crate::platform::hidden_command(ffmpeg)
        .args(["-hide_banner", "-i"])
        .arg(video_path)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stderr);
    let (width, height) = parse_dimensions(&text)?;
    Some((width, height, parse_duration(&text)))
}


/// Replay thread: spawn ffmpeg decoding `video_path` to raw RGBA frames on
/// stdout and forward them as `LiveMessage::Frame`, paced to roughly
/// realtime (or `HUNGER_VIDEO_SPEED`). Loops by default
/// (`HUNGER_VIDEO_LOOP=0` plays once). Knobs: `FFMPEG` (path, default
/// `ffmpeg` on PATH), `HUNGER_VIDEO_FPS` (decoded frames per second,
/// default 10), `HUNGER_VIDEO_WIDTH` (downscale width, default native).
/// Sends `LiveMessage::Closed` when the replay ends or ffmpeg fails.
pub(crate) fn run_video_replay(
    video_path: PathBuf,
    tx: mpsc::SyncSender<LiveMessage>,
    stop: Arc<AtomicBool>,
    control: Arc<Mutex<VideoControlInner>>,
) {
    crate::platform::register_thread_name("video replay");
    let ffmpeg = std::env::var_os("FFMPEG").map_or_else(|| PathBuf::from("ffmpeg"), PathBuf::from);
    let fps = env_f64("HUNGER_VIDEO_FPS", 10.0).clamp(1.0, 60.0);
    let speed = env_f64("HUNGER_VIDEO_SPEED", 1.0).clamp(0.1, 8.0);
    let target_width = std::env::var("HUNGER_VIDEO_WIDTH")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|width| *width >= 160);

    let Some((src_w, src_h, duration)) = probe_info(&ffmpeg, &video_path) else {
        let _ = tx.try_send(LiveMessage::Closed);
        return;
    };
    if let Some(duration) = duration {
        control
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .duration_secs = Some(duration);
    }
    let (out_w, out_h) = match target_width {
        Some(width) => {
            let height = ((width as u64 * src_h as u64) / src_w as u64).max(1) as u32;
            (width, height)
        }
        None => (src_w, src_h),
    };
    let filters = match target_width {
        Some(_) => format!("fps={fps},scale={out_w}:{out_h},format=rgba"),
        None => format!("fps={fps},format=rgba"),
    };

    use std::io::Read;
    use std::process::Stdio;
    let mut pass_offset = 0.0f64;
    'pass: loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let mut command = crate::platform::hidden_command(&ffmpeg);
        command.args(["-v", "error"]);
        if pass_offset > 0.01 {
            command.args(["-ss", &format!("{pass_offset:.3}")]);
        }
        let mut child = match command
            .arg("-i")
            .arg(&video_path)
            .args([
                "-vf", &filters, "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(_) => break,
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            break;
        };
        let mut reader = std::io::BufReader::with_capacity(1 << 20, stdout);
        let frame_len = out_w as usize * out_h as usize * 4;
        let mut buffer = vec![0u8; frame_len];
        let interval = Duration::from_secs_f64(1.0 / (fps * speed));
        let started = Instant::now();
        let mut index: u64 = 0;
        let mut restart_offset: Option<f64> = None;
        loop {
            if stop.load(Ordering::SeqCst) {
                let _ = child.kill();
                break 'pass;
            }
            // Playback controls: seek restarts ffmpeg at the new offset
            // (checked even while paused); pause simply stops pulling
            // frames, backpressuring ffmpeg through the pipe.
            let (paused, seek) = {
                let mut state = control.lock().unwrap_or_else(|e| e.into_inner());
                (state.paused, state.seek.take())
            };
            if let Some(seek) = seek {
                pass_offset = seek.clamp(0.0, duration.unwrap_or(f64::MAX));
                control
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .position_secs = pass_offset;
                let _ = child.kill();
                restart_offset = Some(pass_offset);
                break;
            }
            if paused {
                thread::sleep(Duration::from_millis(40));
                continue;
            }
            if reader.read_exact(&mut buffer).is_err() {
                break;
            }
            if stop.load(Ordering::SeqCst) {
                let _ = child.kill();
                break 'pass;
            }
            let data = std::mem::replace(&mut buffer, vec![0u8; frame_len]);
            let _ = tx.try_send(LiveMessage::Frame(OwnedFrame {
                width: out_w as usize,
                height: out_h as usize,
                data,
            }));
            index += 1;
            control
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .position_secs = pass_offset + index as f64 / fps;
            let due = interval
                .checked_mul(index.min(u32::MAX as u64) as u32)
                .and_then(|offset| started.checked_add(offset));
            if let Some(due) = due {
                let now = Instant::now();
                if due > now {
                    thread::sleep(due - now);
                }
            }
        }
        let _ = child.wait();
        if stop.load(Ordering::SeqCst) {
            break;
        }
        if let Some(offset) = restart_offset {
            pass_offset = offset;
            continue 'pass;
        }
        // Natural end of stream: loop from the start unless disabled.
        let loop_it = control.lock().unwrap_or_else(|e| e.into_inner()).loop_it;
        if !loop_it {
            break;
        }
        pass_offset = 0.0;
    }
    if !stop.load(Ordering::SeqCst) {
        let _ = tx.try_send(LiveMessage::Closed);
    }
}
