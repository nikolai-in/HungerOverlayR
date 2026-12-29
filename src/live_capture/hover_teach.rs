// Teach helpers: unrecognised-icon collection, hover-OCR tooltip
// naming, and the pending-read state they share. Split out of
// live_capture.rs.

use super::*;

/// Loose fingerprint similarity for matching a hovered (highlighted)
/// crop against resting crops / pending reads. Correlations between the
/// same icon highlighted vs resting land below the inbox dedupe
/// threshold (SAME = 0.93) but well above this.
pub(crate) const HOVER_MATCH: f64 = 0.80;
/// How long a hover-OCR read stays pending waiting for the cursor to
/// leave the cell (so the resting crop can be collected and named).
pub(crate) const PENDING_TTL: Duration = Duration::from_secs(600);

/// A hover-OCR name read while the cursor highlighted the cell, whose
/// canonical (resting) crop is not in the Teach inbox yet. Applied by
/// `collect_unknowns` when the steady resting crop is collected:
/// exact reads label it, weaker reads attach it as a suggestion.
/// The highlighted crop itself is never taught directly — its
/// fingerprint stops matching once the highlight goes away.
#[derive(Clone, Debug)]
pub struct PendingTeach {
    pub path: String,
    pub fingerprint: Fingerprint,
    pub exact: bool,
    pub at: Instant,
}

impl PendingTeach {
    pub fn matches(&self, fp: &Fingerprint) -> bool {
        score(&fp.vec, &self.fingerprint.vec, &self.fingerprint.w) >= HOVER_MATCH
            || score(&self.fingerprint.vec, &fp.vec, &fp.w) >= HOVER_MATCH
    }
}


/// Crops of unrecognised cells go to the Teach inbox once they have
/// looked the same for STEADY_SCANS scans (no tooltip/animation over
/// them), each only once. Port of upstream capture.js collectUnknown,
/// except wide cells are collected too (see call site).
///
/// Cells under the cursor are skipped: their highlighted crop differs
/// from the resting icon (duplicate inbox variants, and fingerprints
/// that stop matching once the highlight goes away). A steady resting
/// crop matching a pending hover read is named immediately (labelled
/// for exact reads, suggested otherwise). Returns item paths that were
/// auto-taught, so the caller can reload the matcher index.
pub fn collect_unknowns(
    learn: &mut LearnStore,
    seen: &mut HashMap<String, u8>,
    pending: &mut Vec<PendingTeach>,
    cursor: Option<(f32, f32)>,
    frame: &OwnedFrame,
    cells: &[RecognisedCell],
) -> Vec<String> {
    const STEADY_SCANS: u8 = 3;
    const SENT: u8 = u8::MAX;
    pending.retain(|p| p.at.elapsed() < PENDING_TTL);
    let mut taught = Vec::new();
    let mut now: HashSet<String> = HashSet::new();
    for cell in cells {
        if cell.status != CellStatus::Unknown {
            continue;
        }
        // Ignore empty slots that slipped past looks_empty in the
        // matcher (dim/flat cells): they must not pollute the inbox.
        if cell_looks_empty(frame, cell) {
            continue;
        }
        // Cursor on the cell: highlighted variant — wait for the
        // resting crop (hover OCR handles naming in the meantime).
        // Not inserted into `now`, so its steady counter restarts.
        if let Some((cx, cy)) = cursor {
            if cx >= cell.cell.x as f32
                && cx < (cell.cell.x + cell.cell.w) as f32
                && cy >= cell.cell.y as f32
                && cy < (cell.cell.y + cell.cell.h) as f32
            {
                continue;
            }
        }
        let Some(key) = &cell.key else { continue };
        now.insert(key.clone());
        if seen.get(key) == Some(&SENT) {
            continue;
        }
        let n = seen.get(key).copied().unwrap_or(0) + 1;
        if n >= STEADY_SCANS {
            if let Some(png) = crop_cell_png(frame, cell) {
                let hit = fingerprint_png(&png)
                    .and_then(|fp| pending.iter().position(|p| p.matches(&fp)));
                match hit {
                    Some(pos) => {
                        let p = pending.remove(pos);
                        let file = learn
                            .add_unknown(&png)
                            .or_else(|| learn.known_file_for(&png));
                        if let Some(file) = file {
                            if p.exact {
                                if learn.label(&file, &p.path).is_ok() {
                                    taught.push(p.path.clone());
                                }
                            } else {
                                learn.set_suggestion(&file, &p.path);
                            }
                        }
                    }
                    None => {
                        learn.add_unknown(&png);
                    }
                }
            }
            seen.insert(key.clone(), SENT);
        } else {
            seen.insert(key.clone(), n);
        }
    }
    seen.retain(|key, value| now.contains(key) || *value == SENT);
    if seen.len() > 2000 {
        seen.clear();
    }
    taught
}

/// PNG bytes of one cell's icon box (the same centred square the matcher
/// samples), for Teach collection / hover naming.
pub(crate) fn crop_cell_png(frame: &OwnedFrame, cell: &RecognisedCell) -> Option<Vec<u8>> {
    let b = icon_box(cell.cell, 0.0, 0.0, 1.0);
    let s = b.s.round() as i32;
    let x0 = (b.x.round() as i32).max(0);
    let y0 = (b.y.round() as i32).max(0);
    if s < 8 || x0 + s > frame.width as i32 || y0 + s > frame.height as i32 {
        return None;
    }
    let (w, h) = (s as u32, s as u32);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let src = (((y0 as usize + y as usize) * frame.width) + x0 as usize) * 4;
        let dst = (y * w * 4) as usize;
        let row = (w * 4) as usize;
        if src + row <= frame.data.len() && dst + row <= rgba.len() {
            rgba[dst..dst + row].copy_from_slice(&frame.data[src..src + row]);
        }
    }
    let img = image::ImageBuffer::<image::Rgba<u8>, Vec<u8>>::from_raw(w, h, rgba)?;
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(png)
}

/// Whether the quick-map hold key is currently down (polled, so it
/// works as press-and-hold rather than a registered hotkey toggle).
pub(crate) fn quick_hold_down(vk: u32) -> bool {
    #[cfg(windows)]
    {
        vk != 0
            && unsafe {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk as i32)
            } < 0
    }
    #[cfg(not(windows))]
    {
        let _ = vk;
        false
    }
}

/// Detect the player's red triangle marker on the in-game map screen
/// (small dark-red triangle; the map art itself is grayscale, and
/// our own bright markers are excluded by proximity). Returns the
/// player position in map coordinates via the inverse transform.
/// Runs at full frame resolution (the triangle is only ~16-24px and
/// dilutes into the parchment when downscaled).
pub(crate) fn detect_player_marker(
    rgba: &[u8],
    w: usize,
    h: usize,
    transform: &crate::vision::map_locate::MapTransform,
    exclude_full: &[(i32, i32)],
) -> Option<(f64, f64)> {
    fn is_marker_red(r: u8, g: u8, b: u8) -> bool {
        let (r, g, b) = (r as f32, g as f32, b as f32);
        // Dark maroon triangle; our bright salmon quest markers
        // (r>205) and gold pins (g too high) fall outside this.
        (45.0..=205.0).contains(&r) && r > g * 1.32 && r > b * 1.32
    }
    if transform.s <= 0.0 || rgba.len() < w * h * 4 {
        return None;
    }
    let mut visited = vec![false; w * h];
    let mut best: Option<(f64, f64, usize)> = None;
    let mut stack: Vec<usize> = Vec::new();
    for start in 0..w * h {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        let si = start * 4;
        if !is_marker_red(rgba[si], rgba[si + 1], rgba[si + 2]) {
            continue;
        }
        stack.clear();
        stack.push(start);
        let (mut count, mut sx, mut sy) = (0usize, 0f64, 0f64);
        let (mut minx, mut maxx, mut miny, mut maxy) = (usize::MAX, 0usize, usize::MAX, 0usize);
        while let Some(idx) = stack.pop() {
            let (x, y) = (idx % w, idx / w);
            count += 1;
            sx += x as f64;
            sy += y as f64;
            minx = minx.min(x);
            maxx = maxx.max(x);
            miny = miny.min(y);
            maxy = maxy.max(y);
            for (nx, ny) in [
                (x.wrapping_sub(1), y),
                (x + 1, y),
                (x, y.wrapping_sub(1)),
                (x, y + 1),
            ] {
                if nx >= w || ny >= h {
                    continue;
                }
                let nidx = ny * w + nx;
                if visited[nidx] {
                    continue;
                }
                visited[nidx] = true;
                let ni = nidx * 4;
                if is_marker_red(rgba[ni], rgba[ni + 1], rgba[ni + 2]) {
                    stack.push(nidx);
                }
            }
        }
        let bw = (maxx - minx + 1) as f64;
        let bh = (maxy - miny + 1) as f64;
        let fill = count as f64 / (bw * bh).max(1.0);
        if !(30..=2000).contains(&count) || bw > 110.0 || bh > 110.0 || fill < 0.30 {
            continue;
        }
        let (cx, cy) = (sx / count as f64, sy / count as f64);
        if exclude_full
            .iter()
            .any(|&(ex, ey)| (cx - ex as f64).hypot(cy - ey as f64) < 30.0)
        {
            continue;
        }
        if best.is_none_or(|(_, _, bc)| count > bc) {
            best = Some((cx, cy, count));
        }
    }
    let (cx, cy, _) = best?;
    Some((
        (cx - transform.ox) / transform.s,
        (cy - transform.oy) / transform.s,
    ))
}

#[cfg(windows)]
pub(crate) fn cursor_in_game_frame(window: &GameWindow, frame_w: usize, frame_h: usize) -> Option<(f32, f32)> {
    use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
    let rect = window.rect().ok()?;
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) } == 0 {
        return None;
    }
    // Scale screen pixels into frame pixels: in exclusive mode the
    // game may run at a different resolution than the desktop
    // (GPU-scaled to fill), so window rect and frame size differ.
    let rw = (rect.right - rect.left) as f32;
    let rh = (rect.bottom - rect.top) as f32;
    if rw <= 0.0 || rh <= 0.0 {
        return None;
    }
    let x = (pt.x - rect.left) as f32 * frame_w as f32 / rw;
    let y = (pt.y - rect.top) as f32 * frame_h as f32 / rh;
    (x >= 0.0 && y >= 0.0 && x < frame_w as f32 && y < frame_h as f32).then_some((x, y))
}

#[cfg(not(windows))]
pub(crate) fn cursor_in_game_frame(
    _window: &GameWindow,
    _frame_w: usize,
    _frame_h: usize,
) -> Option<(f32, f32)> {
    None
}

/// Whether a cell's icon box looks like an empty slot (dark and flat) —
/// such slots must not pollute the Teach inbox or trigger hover OCR.
pub(crate) fn cell_looks_empty(frame: &OwnedFrame, cell: &RecognisedCell) -> bool {
    let b = icon_box(cell.cell, 0.0, 0.0, 1.0);
    let view = VisionFrame::new(&frame.data, frame.width, frame.height);
    let vec = sample_box(&view, b.x, b.y, b.s, b.s, N);
    looks_empty(&vec)
}

/// Tooltip crop rect (x, y, w, h) anchored at the hovered CELL (the
/// game draws the tooltip at the cell's left edge, extending right and
/// down). Anchoring to the cursor instead missed the name on wide
/// 2-slot cells: the cursor can sit up to ~164px right of the tooltip's
/// left edge, outside a cursor-relative crop (measured on HungerStash:
/// Auster's name at x=243 with its cell spanning x=219..381).
/// Tooltip width/height in px at this frame height (1080p reference).
pub(crate) fn tooltip_extents(frame_h: usize) -> (i32, i32) {
    let scale = frame_h as f64 / 1080.0;
    (
        (460.0 * scale).round() as i32,
        (340.0 * scale).round() as i32,
    )
}

/// Keep only OCR lines whose centre lands in a real tooltip rect for
/// this cell (normal: right/down of the cell's top-left; flipped:
/// left/up of its bottom-right). The union crop is much larger than
/// either rect and includes gameplay beside/behind the panel; without
/// this filter that world text could false-match an item title.
pub(crate) fn lines_in_tooltip_zone(
    lines: &[crate::journal::OcrLine],
    crop_origin: (u32, u32),
    cell: &crate::vision::grid::Cell,
    frame_h: usize,
) -> Vec<crate::journal::OcrLine> {
    let (tw, th) = tooltip_extents(frame_h);
    let (cx, cy, cw, ch) = (cell.x as i32, cell.y as i32, cell.w as i32, cell.h as i32);
    let in_zone = |x: i32, y: i32| {
        (x >= cx && x <= cx + tw && y >= cy && y <= cy + th)
            || (x >= cx + cw - tw && x <= cx + cw && y >= cy + ch - th && y <= cy + ch)
    };
    lines
        .iter()
        .filter(|l| {
            let x = l.x + crop_origin.0 as i32 + l.w / 2;
            let y = l.y + crop_origin.1 as i32 + l.h / 2;
            in_zone(x, y)
        })
        .cloned()
        .collect()
}

pub fn tooltip_rect_for_cell(
    frame_w: usize,
    frame_h: usize,
    cell: &crate::vision::grid::Cell,
) -> Option<(u32, u32, u32, u32)> {
    // Cover both sides of the cell: the game anchors tooltips at the
    // cell's left edge extending right/down normally, but flips them
    // left/above near the right/bottom screen edges (e.g. toolbelt in
    // the bottom-right corner). One tooltip is on screen at a time, so
    // the larger union crop is safe for OCR matching — and
    // `lines_in_tooltip_zone` discards lines outside the two real
    // tooltip rects, so world text in the union doesn't false-match.
    let (tw, th) = tooltip_extents(frame_h);
    let x0 = (cell.x as i32 - tw).max(0);
    let y0 = (cell.y as i32 - th).max(0);
    let x1 = (cell.x as i32 + cell.w as i32 + tw).min(frame_w as i32);
    let y1 = (cell.y as i32 + cell.h as i32 + th).min(frame_h as i32);
    let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
    (w >= 16 && h >= 16).then_some((x0 as u32, y0 as u32, w, h))
}

/// Best item-title match for OCR lines: the title with the highest
/// similarity to any line, at >= 0.8. Returns (score, item path).
pub fn best_title_match_scored(
    lines: &[crate::journal::OcrLine],
    titles: &[(String, String)],
) -> Option<(f64, String)> {
    let mut best: Option<(f64, String)> = None;
    for line in lines {
        for (title, path) in titles {
            let score = crate::journal::similarity(&line.text, title);
            if score >= 0.8 && best.as_ref().is_none_or(|(b, _)| score > *b) {
                best = Some((score, path.clone()));
            }
        }
    }
    best
}

/// Best item-title match (path only); see `best_title_match_scored`.
pub fn best_title_match(
    lines: &[crate::journal::OcrLine],
    titles: &[(String, String)],
) -> Option<String> {
    best_title_match_scored(lines, titles).map(|(_, path)| path)
}

/// `HUNGER_PERF=1` diagnostics (hover OCR attempts/outcomes).
pub(crate) fn hover_perf_enabled() -> bool {
    static PERF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PERF.get_or_init(|| std::env::var("HUNGER_PERF").is_ok_and(|v| v == "1"))
}

/// Tooltip crop anchored at the hovered cell, written to a temp PNG
/// for OCR. Returns the path and the crop's frame origin (needed to
/// map OCR line boxes back to frame coordinates for zone filtering).
pub(crate) fn tooltip_png_path(
    frame: &OwnedFrame,
    cell: &crate::vision::grid::Cell,
) -> Option<(PathBuf, (u32, u32))> {
    let (x0, y0, w, h) = tooltip_rect_for_cell(frame.width, frame.height, cell)?;
    let img = image::ImageBuffer::<image::Rgba<u8>, Vec<u8>>::from_raw(
        frame.width as u32,
        frame.height as u32,
        frame.data.clone(),
    )?;
    let crop = image::DynamicImage::ImageRgba8(img).crop_imm(x0, y0, w, h);
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let path =
        std::env::temp_dir().join(format!("hunger-hover-{}-{now_ms}.png", std::process::id()));
    crop.save(&path).ok()?;
    Some((path, (x0, y0)))
}

/// Hover naming: when the cursor sits on an unrecognised cell, OCR the
/// tooltip near it and match the read name against known item titles.
/// The caller only invokes this while an inventory-like screen is open
/// (menu_open back-button box: inventory/stash/workbench/loot…), lines
/// are filtered to the cell's tooltip zones, and a name must be read
/// twice in a row before it acts. Confirmed reads attach to the
/// resting inbox crop found by loose fingerprint match (taught
/// immediately at >= 0.99 + index reload, suggested otherwise); when
/// no resting crop exists yet the read is parked as pending and
/// applied by steady collection once the cursor leaves the cell —
/// the highlighted crop itself is never taught (its fingerprint stops
/// matching the resting icon). Throttled (OCR spawns PowerShell);
/// failed attempts (tooltip not rendered yet) retry next hover beat.
#[allow(clippy::too_many_arguments)]
pub(crate) fn maybe_hover_ocr_teach(
    learn: &mut LearnStore,
    attempted: &mut HashMap<String, Instant>,
    last_ocr: &mut Option<Instant>,
    reads: &mut HashMap<String, (String, Instant)>,
    pending: &mut Vec<PendingTeach>,
    item_titles: &mut Option<Vec<(String, String)>>,
    index: &mut Option<IconIndex>,
    recogniser: &mut Option<Recogniser>,
    data_dir: &Path,
    game_window: Option<&GameWindow>,
    frame: &Arc<OwnedFrame>,
    cells: &[RecognisedCell],
) {
    let Some(window) = game_window else { return };
    let Some(cursor) = cursor_in_game_frame(window, frame.width, frame.height) else {
        return;
    };
    hover_ocr_teach_at_cursor(
        learn,
        attempted,
        last_ocr,
        reads,
        pending,
        item_titles,
        index,
        recogniser,
        data_dir,
        cursor,
        Instant::now(),
        frame,
        cells,
    );
}

/// Core of `maybe_hover_ocr_teach` with the cursor position and clock
/// supplied by the caller, so replay/test harnesses can drive the
/// same pipeline over recorded frames with a synthetic cursor.
/// `cursor` is in frame pixels; `now` is the (possibly simulated)
/// current instant used for throttles and pending-read expiry.
#[allow(clippy::too_many_arguments)]
pub fn hover_ocr_teach_at_cursor(
    learn: &mut LearnStore,
    attempted: &mut HashMap<String, Instant>,
    last_ocr: &mut Option<Instant>,
    reads: &mut HashMap<String, (String, Instant)>,
    pending: &mut Vec<PendingTeach>,
    item_titles: &mut Option<Vec<(String, String)>>,
    index: &mut Option<IconIndex>,
    recogniser: &mut Option<Recogniser>,
    data_dir: &Path,
    cursor: (f32, f32),
    now: Instant,
    frame: &Arc<OwnedFrame>,
    cells: &[RecognisedCell],
) {
    let (cx, cy) = cursor;
    if last_ocr.is_some_and(|t| now.duration_since(t) < Duration::from_millis(800)) {
        return;
    }
    let Some(cell) = cells.iter().find(|c| {
        matches!(c.status, CellStatus::Unknown | CellStatus::Pending)
            && cx >= c.cell.x as f32
            && cx < (c.cell.x + c.cell.w) as f32
            && cy >= c.cell.y as f32
            && cy < (c.cell.y + c.cell.h) as f32
            && !cell_looks_empty(frame, c)
    }) else {
        return;
    };
    let Some(key) = cell.key.clone() else { return };
    // Retry quickly: the first attempt often lands before the tooltip
    // has rendered (hover delay), and must not consume the cell for
    // the whole hover. (2.5s retries sailed past typical hover times
    // when scanning a stash.)
    if attempted
        .get(&key)
        .is_some_and(|t| now.duration_since(*t) < Duration::from_millis(800))
    {
        return;
    }
    attempted.insert(key.clone(), now);
    if attempted.len() > 2000 {
        attempted.clear();
    }
    *last_ocr = Some(now);
    pending.retain(|p| now.duration_since(p.at) < PENDING_TTL);

    // The held crop (highlighted variant) + its fingerprint. Dedup by
    // icon, not just cell key: the same item re-hovered elsewhere
    // (scroll/relayout changes the key) must not re-OCR once a resting
    // crop for it already carries a suggestion.
    let crop_png = crop_cell_png(frame, cell);
    let crop_fp = crop_png.as_deref().and_then(fingerprint_png);
    if let Some(png) = &crop_png {
        if let Some(file) = learn.known_file_for_threshold(png, HOVER_MATCH) {
            if learn.suggestion(&file).is_some() {
                return;
            }
        }
    }

    // Lazily load (title, path) pairs for items/gathering from the game data.
    if item_titles.is_none() {
        let titles = crate::db::Database::load_from_dir(data_dir).map(|db| {
            db.records
                .iter()
                .filter(|r| r.section == "items" || r.section == "gathering")
                .map(|r| (r.title.clone(), r.path()))
                .collect::<Vec<_>>()
        });
        *item_titles = titles;
    }
    let Some(titles) = item_titles.as_ref() else {
        return;
    };
    let Some((png_path, origin)) = tooltip_png_path(frame, &cell.cell) else {
        return;
    };
    let lines = crate::ocr::ocr_png(&png_path).unwrap_or_default();
    let _ = std::fs::remove_file(&png_path);
    // Discard gameplay/world text elsewhere in the union crop: only
    // lines inside this cell's tooltip zones may name the item.
    let lines = lines_in_tooltip_zone(&lines, origin, &cell.cell, frame.height);
    let matched = best_title_match_scored(&lines, titles);
    if hover_perf_enabled() {
        eprintln!(
            "[hover-ocr] cell=({},{}) {}x{} wide={} cursor=({cx:.0},{cy:.0}) lines={} matched={matched:?}",
            cell.cell.x,
            cell.cell.y,
            cell.cell.w,
            cell.cell.h,
            cell.cell.wide,
            lines.len()
        );
    }
    let Some((score, path)) = matched else {
        reads.remove(&key);
        return;
    };
    // Stability: the same name must be read twice in a row (first
    // attempts land while the tooltip is still rendering, and
    // transient text must not teach) — unless the read is exact
    // (>= 0.99 against the full title list, which transient text
    // essentially never produces): fast hovers rarely dwell long
    // enough for a second read, and exact reads were the ones
    // auto-teaching in the HungerStash replay test anyway.
    let confirmed = score >= 0.99
        || reads
            .get(&key)
            .is_some_and(|(p, t)| *p == path && now.duration_since(*t) < Duration::from_secs(15));
    if !confirmed {
        reads.insert(key.clone(), (path, now));
        return;
    }
    reads.remove(&key);
    let Some(png) = crop_png else { return };
    match learn.known_file_for_threshold(&png, HOVER_MATCH) {
        Some(file) => {
            if score >= 0.99 {
                // Exact read on the resting crop: teach it and reload
                // the matcher so this item badges/prices from the
                // next scan.
                if learn.label(&file, &path).is_ok() {
                    if let Some(mut idx) = load_icon_index(data_dir) {
                        augment_learned(&mut idx, data_dir);
                        *index = Some(idx);
                        *recogniser = Some(Recogniser::new(600));
                    }
                    if hover_perf_enabled() {
                        eprintln!("[hover-ocr] auto-taught {path} (score {score:.2})");
                    }
                }
            } else {
                learn.set_suggestion(&file, &path);
            }
        }
        None => {
            // No resting crop in the inbox yet: park the read. Steady
            // collection applies it to the unhighlighted crop it takes
            // after the cursor leaves this cell.
            if let Some(fp) = crop_fp {
                if !pending.iter().any(|p| p.path == path && p.matches(&fp)) {
                    pending.push(PendingTeach {
                        path: path.clone(),
                        fingerprint: fp,
                        exact: score >= 0.99,
                        at: now,
                    });
                    if pending.len() > 32 {
                        pending.remove(0);
                    }
                }
            }
            if hover_perf_enabled() {
                eprintln!("[hover-ocr] pending {path} (score {score:.2})");
            }
        }
    }
}
