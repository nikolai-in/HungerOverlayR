// Safe Windows game-window capture and Journal/OCR orchestration.
// This module records no game memory and performs no DLL injection.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

use crate::{
    db::Database,
    journal::{journal_heading, list_box, match_journal, prepare_list_image},
    ocr::ocr_png,
    platform,
    progress::{apply_sync, LocalProgress},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JournalSyncKind {
    Active,
    Done,
}

#[derive(Clone, Debug, PartialEq)]
pub struct JournalSyncResult {
    pub ok: bool,
    pub message: String,
    pub kind: Option<JournalSyncKind>,
    pub quests: Vec<String>,
    pub unmatched: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaptureStatus {
    pub message: String,
    pub game_found: bool,
}

#[derive(Clone, Debug)]
struct ScreenshotFrame {
    path: PathBuf,
}

pub struct CaptureService {
    data_dir: PathBuf,
    local_progress_path: PathBuf,
    character: String,
    window_title: String,
    busy: bool,
    local: LocalProgress,
    status: CaptureStatus,
}

impl CaptureService {
    pub fn new(
        data_dir: &Path,
        local_progress_path: &Path,
        character: &str,
        window_title: &str,
    ) -> Self {
        let local = fs::read_to_string(local_progress_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<LocalProgress>(&raw).ok())
            .unwrap_or_default();
        Self {
            data_dir: data_dir.to_path_buf(),
            local_progress_path: local_progress_path.to_path_buf(),
            character: character.to_string(),
            window_title: window_title.to_string(),
            busy: false,
            local,
            status: CaptureStatus::default(),
        }
    }

    pub fn set_character(&mut self, character: &str) {
        self.character = character.to_string();
    }

    pub fn set_window_title(&mut self, title: &str) {
        self.window_title = title.to_string();
    }

    pub fn status(&self) -> &CaptureStatus {
        &self.status
    }

    pub fn sync_journal(&mut self) -> JournalSyncResult {
        if self.busy {
            return JournalSyncResult {
                ok: false,
                message: "Already reading the Journal...".to_string(),
                kind: None,
                quests: Vec::new(),
                unmatched: Vec::new(),
            };
        }
        self.busy = true;
        let result = self.sync_journal_inner();
        self.busy = false;
        result
    }

    fn sync_journal_inner(&mut self) -> JournalSyncResult {
        if !platform::find_window_title(&self.window_title) {
            self.status = CaptureStatus {
                message: format!(
                    "Couldn't find the game window titled \"{}\".",
                    self.window_title
                ),
                game_found: false,
            };
            return JournalSyncResult {
                ok: false,
                message: self.status.message.clone(),
                kind: None,
                quests: Vec::new(),
                unmatched: Vec::new(),
            };
        }
        self.status.game_found = true;

        let Some(frame) = capture_window_screenshot(&self.window_title) else {
            self.status.message = "Couldn't capture the game window.".to_string();
            return JournalSyncResult {
                ok: false,
                message: self.status.message.clone(),
                kind: None,
                quests: Vec::new(),
                unmatched: Vec::new(),
            };
        };

        let Some(image) = image::open(&frame.path).ok().map(|i| i.to_rgba8()) else {
            self.status.message = "Captured frame couldn't be decoded.".to_string();
            return JournalSyncResult {
                ok: false,
                message: self.status.message.clone(),
                kind: None,
                quests: Vec::new(),
                unmatched: Vec::new(),
            };
        };
        let (width, height) = image.dimensions();
        let box_rect = list_box(width, height);
        if box_rect.width == 0 || box_rect.height == 0 {
            self.status.message = "Journal list area is empty.".to_string();
            return JournalSyncResult {
                ok: false,
                message: self.status.message.clone(),
                kind: None,
                quests: Vec::new(),
                unmatched: Vec::new(),
            };
        }
        let Some(processed) = prepare_list_image(image.as_raw(), width, height) else {
            self.status.message = "Couldn't prepare the Journal image for OCR.".to_string();
            return JournalSyncResult {
                ok: false,
                message: self.status.message.clone(),
                kind: None,
                quests: Vec::new(),
                unmatched: Vec::new(),
            };
        };
        let ocr_path =
            std::env::temp_dir().join(format!("hunger-overlay-journal-{}.png", std::process::id()));
        if processed
            .write_to(
                &mut std::fs::File::create(&ocr_path).ok().unwrap_or_else(|| {
                    let _ = std::fs::remove_file(&ocr_path);
                    std::fs::File::create(&ocr_path).unwrap()
                }),
                image::ImageFormat::Png,
            )
            .is_err()
        {
            self.status.message = "Couldn't write the OCR image.".to_string();
            return JournalSyncResult {
                ok: false,
                message: self.status.message.clone(),
                kind: None,
                quests: Vec::new(),
                unmatched: Vec::new(),
            };
        }

        let lines = match ocr_png(&ocr_path) {
            Ok(lines) => lines,
            Err(error) => {
                let _ = fs::remove_file(&ocr_path);
                self.status.message = error;
                return JournalSyncResult {
                    ok: false,
                    message: self.status.message.clone(),
                    kind: None,
                    quests: Vec::new(),
                    unmatched: Vec::new(),
                };
            }
        };
        let _ = fs::remove_file(&ocr_path);
        let _ = fs::remove_file(frame.path);

        let kind = match journal_heading(&lines) {
            Some("active") => JournalSyncKind::Active,
            Some("done") => JournalSyncKind::Done,
            _ => {
                self.status.message =
                    "The Journal isn't open or no quest list was found.".to_string();
                return JournalSyncResult {
                    ok: false,
                    message: self.status.message.clone(),
                    kind: None,
                    quests: Vec::new(),
                    unmatched: Vec::new(),
                };
            }
        };

        let db_path = self.data_dir.join("db.json");
        let Some(db) = Database::load_from_file(&db_path) else {
            self.status.message = "No quest data yet: data/db.json is missing.".to_string();
            return JournalSyncResult {
                ok: false,
                message: self.status.message.clone(),
                kind: None,
                quests: Vec::new(),
                unmatched: Vec::new(),
            };
        };
        let quests: Vec<crate::db::Record> = db.quests().cloned().collect();
        let known: HashSet<String> = HashSet::new();
        let matched = match_journal(&lines, &quests, Some(&known));
        if matched.quests.is_empty() {
            self.status.message = "Read the Journal but recognised no quests.".to_string();
            return JournalSyncResult {
                ok: false,
                message: self.status.message.clone(),
                kind: Some(kind),
                quests: Vec::new(),
                unmatched: matched.unmatched,
            };
        }

        let ids: Vec<String> = matched.quests.iter().map(|q| q.id.clone()).collect();
        let kind_string = match kind {
            JournalSyncKind::Active => "active",
            JournalSyncKind::Done => "done",
        };
        let change = apply_sync(
            &mut self.local,
            &self.character,
            kind_string,
            &ids,
            &quests,
            &chrono_now_iso(),
        );
        if let Ok(raw) = serde_json::to_vec_pretty(&self.local) {
            if let Some(parent) = self.local_progress_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let tmp = self.local_progress_path.with_extension("json.tmp");
            if fs::write(&tmp, raw).is_ok() {
                let _ = fs::rename(tmp, &self.local_progress_path);
            }
        }

        let list_name = if kind_string == "active" {
            "active"
        } else {
            "completed"
        };
        let message = format!(
            "Synced {} {} quest{} · {} marked done.",
            matched.quests.len(),
            list_name,
            if matched.quests.len() == 1 { "" } else { "s" },
            change.added.len()
        );
        self.status.message = message.clone();
        JournalSyncResult {
            ok: true,
            message,
            kind: Some(match kind_string {
                "active" => JournalSyncKind::Active,
                _ => JournalSyncKind::Done,
            }),
            quests: matched.quests.into_iter().map(|q| q.title).collect(),
            unmatched: matched.unmatched,
        }
    }
}

/// Capture the game window titled `window_title` to a temporary PNG and
/// return its path (the caller deletes it). Used by the Map tab's OCR map
/// detection, which OCRs a full frame. `None` when the window isn't found
/// or the capture fails.
pub fn capture_window_to_png(window_title: &str) -> Option<PathBuf> {
    capture_window_screenshot(window_title).map(|frame| frame.path)
}

fn chrono_now_iso() -> String {
    #[cfg(windows)]
    {
        let output = platform::hidden_command("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "(Get-Date).ToUniversalTime().ToString('s')+'Z'",
            ])
            .output();
        if let Ok(output) = output {
            if output.status.success() {
                return String::from_utf8_lossy(&output.stdout).trim().to_string();
            }
        }
    }
    "unknown".to_string()
}

#[cfg(windows)]
fn capture_window_screenshot(title: &str) -> Option<ScreenshotFrame> {
    use std::process::Stdio;

    let script = r#"
param([string]$Title,[string]$Output)
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;using System.Runtime.InteropServices;
public class WCap { [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out RECT r); [StructLayout(LayoutKind.Sequential)] public struct RECT{public int Left,Top,Right,Bottom;} }
"@
$p=Get-Process | Where-Object {$_.MainWindowTitle.Trim() -eq $Title.Trim()} | Select-Object -First 1
if(-not $p){exit 2}
$r=New-Object WCap+RECT
[WCap]::GetWindowRect($p.MainWindowHandle,[ref]$r)|Out-Null
$w=$r.Right-$r.Left;$h=$r.Bottom-$r.Top
if($w -le 0 -or $h -le 0){exit 3}
$bmp=New-Object System.Drawing.Bitmap($w,$h)
$g=[System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($r.Left,$r.Top,0,0,$bmp.Size)
$bmp.Save($Output,[System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose();$bmp.Dispose()
Write-Output "$w,$h"
"#;
    let temp_dir = std::env::temp_dir();
    let script_path = temp_dir.join(format!("hunger-overlay-capture-{}.ps1", std::process::id()));
    let image_path = temp_dir.join(format!(
        "hunger-overlay-capture-{}-{}.png",
        std::process::id(),
        Instant::now().elapsed().as_millis()
    ));
    fs::write(&script_path, script).ok()?;
    let output = platform::hidden_command("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&script_path)
        .arg("-Title")
        .arg(title)
        .arg("-Output")
        .arg(&image_path)
        .stdout(Stdio::piped())
        .output()
        .ok()?;
    let _ = fs::remove_file(&script_path);
    if !output.status.success() {
        return None;
    }
    let size = String::from_utf8_lossy(&output.stdout);
    let (width, height) = size.trim().split_once(',').and_then(|(w, h)| {
        let width: u32 = w.trim().parse().ok()?;
        let height: u32 = h.trim().parse().ok()?;
        Some((width, height))
    })?;
    if !image_path.exists() {
        return None;
    }
    let _ = (width, height);
    Some(ScreenshotFrame { path: image_path })
}

#[cfg(not(windows))]
fn capture_window_screenshot(_title: &str) -> Option<ScreenshotFrame> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_service_requires_a_window() {
        let dir = std::env::temp_dir().join(format!("ho-capture-{}", std::process::id()));
        let local = dir.join("journal-progress.json");
        let mut service = CaptureService::new(&dir, &local, "me", "HUNGER");
        let r = service.sync_journal();
        assert!(!r.ok);
        assert!(!r.message.is_empty());
        let _ = fs::remove_dir_all(dir);
    }
}
