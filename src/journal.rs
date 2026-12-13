// Journal OCR matching, list box extraction, and key helpers.
use std::collections::{HashMap, HashSet};

use image::{imageops::FilterType, DynamicImage, ImageBuffer, Luma};
use serde::{Deserialize, Serialize};

use crate::db::Record;

const TITLE_MIN: f64 = 0.8;
const KNOWN_TITLE_MIN: f64 = 0.7;
const KNOWN_BONUS: f64 = 0.1;
const GIVER_MIN: f64 = 0.6;
const HEADING_MIN: f64 = 0.7;

const LIST_1440_X0: f64 = 80.0;
const LIST_1440_Y0: f64 = 140.0;
const LIST_1440_X1: f64 = 720.0;
const LIST_1440_Y1: f64 = 1320.0;
const OCR_HEIGHT: f64 = 2880.0;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OcrLine {
    pub text: String,
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    #[serde(default)]
    pub w: i32,
    #[serde(default)]
    pub h: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MatchedQuest {
    pub id: String,
    pub title: String,
    pub score: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct JournalMatchResult {
    pub quests: Vec<MatchedQuest>,
    pub unmatched: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListBox {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
}

pub fn norm(s: &str) -> String {
    let mut letters = String::with_capacity(s.len());
    for c in s.chars() {
        let lower = c.to_ascii_lowercase();
        let mapped = match lower {
            '0' => 'o',
            '1' | '|' | '!' => 'l',
            '5' => 's',
            'a'..='z' => lower,
            _ => continue,
        };
        letters.push(mapped);
    }
    letters.replace("rn", "m")
}

fn distance(a: &str, b: &str) -> usize {
    if a == b {
        return 0;
    }
    let a_bytes = a.as_bytes();
    let b_bytes = b.as_bytes();
    let mut prev: Vec<usize> = (0..=b_bytes.len()).collect();
    for (i, &ca) in a_bytes.iter().enumerate() {
        let mut cur = Vec::with_capacity(b_bytes.len() + 1);
        cur.push(i + 1);
        for (j, &cb) in b_bytes.iter().enumerate() {
            let cost = usize::from(ca != cb);
            let next = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
            cur.push(next);
        }
        prev = cur;
    }
    prev[b_bytes.len()]
}

pub fn similarity(a: &str, b: &str) -> f64 {
    let x = norm(a);
    let y = norm(b);
    if x.is_empty() || y.is_empty() {
        return 0.0;
    }
    let max_len = x.len().max(y.len()) as f64;
    1.0 - (distance(&x, &y) as f64 / max_len)
}

pub fn journal_heading(lines: &[OcrLine]) -> Option<&'static str> {
    let mut best: Option<&'static str> = None;
    let mut score = HEADING_MIN;
    for l in lines {
        for (kind, text) in [("active", "Active Quests"), ("done", "Completed Quests")] {
            let s = similarity(&l.text, text);
            if s >= score {
                best = Some(kind);
                score = s;
            }
        }
    }
    best
}

fn giver_label(q: &Record) -> &str {
    q.giver_name.as_deref().or(q.giver.as_deref()).unwrap_or("")
}

fn is_giver_line(text: &str, quests: &[Record]) -> bool {
    quests
        .iter()
        .any(|q| similarity(text, giver_label(q)) >= GIVER_MIN)
}

pub fn match_journal(
    lines: &[OcrLine],
    quests: &[Record],
    known: Option<&HashSet<String>>,
) -> JournalMatchResult {
    let mut found = Vec::new();
    let mut unmatched = Vec::new();
    let mut seen = HashSet::new();

    for (i, line) in lines.iter().enumerate() {
        let mut best: Option<&Record> = None;
        let mut best_score = 0.0;
        let line_norm = norm(&line.text);
        for q in quests {
            let is_known = known.is_some_and(|k| k.contains(&q.id));
            let min = if is_known { KNOWN_TITLE_MIN } else { TITLE_MIN };
            let mut s = similarity(&line.text, &q.title);
            let title_norm = norm(&q.title);
            if s < min && title_norm.len() >= 6 && line_norm.starts_with(&title_norm) {
                s = min;
            }
            if s < min {
                continue;
            }
            if is_known {
                s += KNOWN_BONUS;
            }
            if i > 0 {
                let above = &lines[i - 1].text;
                if similarity(above, giver_label(q)) >= GIVER_MIN {
                    s += 0.5;
                }
            }
            if s > best_score {
                best = Some(q);
                best_score = s;
            }
        }
        if let Some(best_q) = best {
            if seen.insert(best_q.id.clone()) {
                found.push(MatchedQuest {
                    id: best_q.id.clone(),
                    title: best_q.title.clone(),
                    score: best_score.min(1.0),
                });
            }
        } else if journal_heading(std::slice::from_ref(line)).is_none()
            && !is_giver_line(&line.text, quests)
        {
            unmatched.push(line.text.clone());
        }
    }

    JournalMatchResult {
        quests: found,
        unmatched,
    }
}

pub fn prerequisites(ids: &[String], quests: &[Record]) -> Vec<String> {
    let by_id: HashMap<&str, &Record> = quests.iter().map(|q| (q.id.as_str(), q)).collect();
    let mut out = Vec::new();
    let mut out_set = HashSet::new();
    for id in ids {
        let mut cur = by_id.get(id.as_str()).copied();
        while let Some(q) = cur {
            let Some(after) = q.after.as_deref().filter(|a| !a.is_empty()) else {
                break;
            };
            if !out_set.insert(after.to_string()) {
                break;
            }
            out.push(after.to_string());
            cur = by_id.get(after).copied();
        }
    }
    let active_set: HashSet<&str> = ids.iter().map(String::as_str).collect();
    out.retain(|id| !active_set.contains(id.as_str()));
    out
}

pub fn list_box(width: u32, height: u32) -> ListBox {
    let k = height as f64 / 1440.0;
    let x0 = (LIST_1440_X0 * k).round() as u32;
    let y0 = (LIST_1440_Y0 * k).round() as u32;
    let x1 = width.min((LIST_1440_X1 * k).round() as u32);
    let y1 = height.min((LIST_1440_Y1 * k).round() as u32);
    ListBox {
        left: x0.min(width),
        top: y0.min(height),
        width: x1.saturating_sub(x0),
        height: y1.saturating_sub(y0),
    }
}

pub fn prepare_list_image(rgba: &[u8], width: u32, height: u32) -> Option<DynamicImage> {
    let img = ImageBuffer::from_raw(width, height, rgba.to_vec())?;
    let dyn_img = DynamicImage::ImageRgba8(img);
    let b = list_box(width, height);
    if b.width == 0 || b.height == 0 {
        return None;
    }
    let cropped = dyn_img.crop_imm(b.left, b.top, b.width, b.height);
    let scale = OCR_HEIGHT / height.max(1) as f64;
    let dst_w = ((b.width as f64 * scale).round() as u32).max(1);
    let dst_h = ((b.height as f64 * scale).round() as u32).max(1);
    let resized = cropped
        .resize_exact(dst_w, dst_h, FilterType::Lanczos3)
        .to_luma8();

    // Invert and contrast-normalise (dark text on light background).
    let mut min_v = 255u8;
    let mut max_v = 0u8;
    for p in resized.pixels() {
        let inv = 255 - p.0[0];
        min_v = min_v.min(inv);
        max_v = max_v.max(inv);
    }
    let span = (max_v.saturating_sub(min_v)).max(1) as u32;
    let mut out = ImageBuffer::new(dst_w, dst_h);
    for (x, y, p) in resized.enumerate_pixels() {
        let inv = 255 - p.0[0];
        let norm_v = (((inv.saturating_sub(min_v)) as u32 * 255) / span) as u8;
        out.put_pixel(x, y, Luma([norm_v]));
    }
    Some(DynamicImage::ImageLuma8(out))
}

pub fn virtual_key(key: &str) -> Option<i32> {
    if key.len() != 1 {
        return None;
    }
    let c = key.chars().next()?.to_ascii_uppercase();
    if c.is_ascii_uppercase() || c.is_ascii_digit() {
        Some(c as i32)
    } else {
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchEvent {
    Key,
    Focus(bool),
}

pub fn parse_watch_line(line: &str) -> Option<WatchEvent> {
    match line.trim() {
        "key" => Some(WatchEvent::Key),
        "focus game" => Some(WatchEvent::Focus(true)),
        "focus other" => Some(WatchEvent::Focus(false)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progress::{apply_sync, empty_local, merge_progress, set_marked, LOCAL_CHARACTER};

    fn sample_quests() -> Vec<Record> {
        let rows = [
            (
                "the-gavroche-family",
                "The Gavroche Family",
                "eloise",
                "Eloise",
                None,
            ),
            (
                "last-embers",
                "Last Embers",
                "eloise",
                "Eloise",
                Some("the-gavroche-family"),
            ),
            ("still-alive", "Still Alive", "louis", "Louis", None),
            (
                "gardon-s-gambit",
                "Gardon's Gambit",
                "louis",
                "Louis",
                Some("still-alive"),
            ),
            ("gardon-s-fort", "Gardon's Fort", "louis", "Louis", None),
            (
                "sweet-lubrication",
                "Sweet Lubrication",
                "mr-sweet",
                "Mr Sweet",
                None,
            ),
            ("seeing-clearly", "Seeing Clearly", "piro", "Piro", None),
            ("bearing-arms", "Bearing Arms", "reynauld", "Reynauld", None),
        ];
        rows.into_iter()
            .map(|(id, title, giver, giver_name, after)| Record {
                id: id.to_string(),
                title: title.to_string(),
                giver: Some(giver.to_string()),
                giver_name: Some(giver_name.to_string()),
                after: after.map(str::to_string),
                ..Default::default()
            })
            .collect()
    }

    fn ocr_lines(texts: &[&str]) -> Vec<OcrLine> {
        texts
            .iter()
            .enumerate()
            .map(|(i, t)| OcrLine {
                text: (*t).to_string(),
                x: 0,
                y: (i * 50) as i32,
                w: 100,
                h: 20,
            })
            .collect()
    }

    #[test]
    fn similarity_and_heading_and_matching() {
        assert_eq!(similarity("GARDON'S GAMBIT", "Gardons Gambit"), 1.0);
        assert!(similarity("Active Qyests", "Active Quests") > 0.9);
        assert!(similarity("Last Embers", "Bearing Arms") < 0.5);

        let lines = ocr_lines(&[
            "Active Qyests",
            "ELOISE",
            "Last Embers",
            "LOUIS",
            "Gardon's Gambit",
            "MR SWEET",
            "Sweet Lubrication",
            "PIRO",
            "Seeing Clearly",
            "REMS AULD",
            "Bearing Arms",
        ]);
        assert_eq!(journal_heading(&lines), Some("active"));
        assert_eq!(
            journal_heading(&ocr_lines(&["Completed Qucsts"])),
            Some("done")
        );
        assert_eq!(
            journal_heading(&ocr_lines(&["INVENTORY", "Bearing Arms"])),
            None
        );

        let quests = sample_quests();
        let res = match_journal(&lines, &quests, None);
        let ids: Vec<&str> = res.quests.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "last-embers",
                "gardon-s-gambit",
                "sweet-lubrication",
                "seeing-clearly",
                "bearing-arms",
            ]
        );
        assert!(res.unmatched.is_empty());

        let noisy = ocr_lines(&["LOUIS", "Gard0n's Garnbit", "Last Embers #"]);
        let res2 = match_journal(&noisy, &quests, None);
        let ids2: Vec<&str> = res2.quests.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(ids2, vec!["gardon-s-gambit", "last-embers"]);
    }

    #[test]
    fn known_quests_from_game_saves_lower_threshold_and_break_ties() {
        let quests = vec![
            Record {
                id: "last-embers".to_string(),
                title: "Last Embers".to_string(),
                giver: Some("eloise".to_string()),
                giver_name: Some("Eloise".to_string()),
                ..Default::default()
            },
            Record {
                id: "lost-ember".to_string(),
                title: "Lost Ember".to_string(),
                giver: Some("piro".to_string()),
                giver_name: Some("Piro".to_string()),
                ..Default::default()
            },
        ];
        let rough = ocr_lines(&["Lxst Exbxrs"]);
        assert!(match_journal(&rough, &quests, None).quests.is_empty());
        let known_last: HashSet<String> = ["last-embers".to_string()].into_iter().collect();
        assert_eq!(
            match_journal(&rough, &quests, Some(&known_last)).quests[0].id,
            "last-embers"
        );

        let close = ocr_lines(&["Last Ember"]);
        assert_eq!(
            match_journal(&close, &quests, None).quests[0].id,
            "last-embers"
        );
        let known_lost: HashSet<String> = ["lost-ember".to_string()].into_iter().collect();
        assert_eq!(
            match_journal(&close, &quests, Some(&known_lost)).quests[0].id,
            "lost-ember"
        );
    }

    #[test]
    fn prerequisites_and_sync_and_merge() {
        let quests = sample_quests();
        let mut prereq = prerequisites(
            &["last-embers".to_string(), "gardon-s-gambit".to_string()],
            &quests,
        );
        prereq.sort();
        assert_eq!(prereq, vec!["still-alive", "the-gavroche-family"]);

        let mut local = empty_local();
        let mut r = apply_sync(
            &mut local,
            "me",
            "active",
            &["last-embers".to_string(), "gardon-s-gambit".to_string()],
            &quests,
            "t1",
        );
        r.added.sort();
        assert_eq!(r.added, vec!["still-alive", "the-gavroche-family"]);
        assert_eq!(
            local.characters["me"].active,
            vec!["last-embers", "gardon-s-gambit"]
        );

        apply_sync(
            &mut local,
            "me",
            "done",
            &["last-embers".to_string()],
            &quests,
            "t2",
        );
        assert!(local.characters["me"]
            .done
            .contains(&"last-embers".to_string()));
        assert_eq!(local.characters["me"].active, vec!["gardon-s-gambit"]);

        let mut local2 = empty_local();
        set_marked(&mut local2, "me", "bearing-arms", true);
        set_marked(&mut local2, "me", "still-alive", false);
        let m = merge_progress(None, Some(&local2), None);
        assert_eq!(m.characters["me"].done, vec!["bearing-arms"]);

        let empty_merged = merge_progress(None, Some(&empty_local()), None);
        assert_eq!(
            empty_merged.characters.keys().cloned().collect::<Vec<_>>(),
            vec![LOCAL_CHARACTER.to_string()]
        );
    }

    #[test]
    fn list_box_virtual_key_and_parse_watch_line() {
        assert_eq!(
            list_box(3440, 1440),
            ListBox {
                left: 80,
                top: 140,
                width: 640,
                height: 1180
            }
        );
        assert_eq!(
            list_box(1920, 1080),
            ListBox {
                left: 60,
                top: 105,
                width: 480,
                height: 885
            }
        );
        assert_eq!(virtual_key("j"), Some(0x4a));
        assert_eq!(virtual_key("7"), Some(0x37));
        assert_eq!(virtual_key("F1"), None);
        assert_eq!(parse_watch_line("key"), Some(WatchEvent::Key));
        assert_eq!(
            parse_watch_line("focus game\r"),
            Some(WatchEvent::Focus(true))
        );
        assert_eq!(
            parse_watch_line(" focus other"),
            Some(WatchEvent::Focus(false))
        );
        assert_eq!(parse_watch_line("Exception: boom"), None);
    }
}
