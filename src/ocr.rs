// Windows OCR integration and Journal list parsing.
// The Windows.Media.Ocr implementation is invoked through PowerShell only on cfg(windows).
// Matching/region extraction stays in journal.rs and remains unit-testable on every platform.

use std::{path::Path, process::Command};

use crate::journal::OcrLine;

pub fn ocr_png(png_path: &Path) -> Result<Vec<OcrLine>, String> {
    #[cfg(windows)]
    {
        let script = r#"
param([Parameter(Mandatory=$true)][string]$Path)
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[System.Text.Encoding]::UTF8
try {
  Add-Type -AssemblyName System.Runtime.WindowsRuntime
  $null=[Windows.Storage.StorageFile,Windows.Storage,ContentType=WindowsRuntime]
  $null=[Windows.Media.Ocr.OcrEngine,Windows.Foundation,ContentType=WindowsRuntime]
  $null=[Windows.Graphics.Imaging.BitmapDecoder,Windows.Graphics,ContentType=WindowsRuntime]
  $null=[Windows.Globalization.Language,Windows.Globalization,ContentType=WindowsRuntime]
  $asTask=([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' })[0]
  function Await($op,[type]$t){$task=$asTask.MakeGenericMethod($t).Invoke($null,@($op));$task.Wait();$task.Result}
  $engine=[Windows.Media.Ocr.OcrEngine]::TryCreateFromLanguage([Windows.Globalization.Language]::new('en-US'))
  if(-not $engine){$engine=[Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages()}
  if(-not $engine){throw 'No Windows OCR language is installed'}
  $file=Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($Path)) ([Windows.Storage.StorageFile])
  $stream=Await ($file.OpenAsync([Windows.Storage.FileAccessMode]::Read)) ([Windows.Storage.Streams.IRandomAccessStream])
  $decoder=Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
  $bitmap=Await ($decoder.GetSoftwareBitmapAsync()) ([Windows.Graphics.Imaging.SoftwareBitmap])
  $result=Await ($engine.RecognizeAsync($bitmap)) ([Windows.Media.Ocr.OcrResult])
  $lines=@(foreach($l in $result.Lines){$r=@($l.Words|ForEach-Object{$_.BoundingRect});$x0=($r|ForEach-Object{$_.X}|Measure-Object -Minimum).Minimum;$y0=($r|ForEach-Object{$_.Y}|Measure-Object -Minimum).Minimum;$x1=($r|ForEach-Object{$_.X+$_.Width}|Measure-Object -Maximum).Maximum;$y1=($r|ForEach-Object{$_.Y+$_.Height}|Measure-Object -Maximum).Maximum;[pscustomobject]@{text=$l.Text;x=[int]$x0;y=[int]$y0;w=[int]($x1-$x0);h=[int]($y1-$y0)}})
  $stream.Dispose()
  ConvertTo-Json -Compress -Depth 4 @{lines=$lines}
} catch {ConvertTo-Json -Compress @{error=$_.Exception.Message}}
"#;
        let temp_dir = std::env::temp_dir();
        let script_path = temp_dir.join(format!("hunger-overlay-ocr-{}.ps1", std::process::id()));
        std::fs::write(&script_path, script)
            .map_err(|e| format!("couldn't write OCR script: {e}"))?;
        let output = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&script_path)
            .arg("-Path")
            .arg(png_path)
            .output()
            .map_err(|e| format!("couldn't run Windows OCR: {e}"))?;
        let _ = std::fs::remove_file(script_path);
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!("Windows OCR didn't run: {}", stderr.trim()));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let parsed: serde_json::Value = serde_json::from_str(stdout.trim())
            .map_err(|e| format!("bad Windows OCR JSON: {e}"))?;
        if let Some(error) = parsed.get("error").and_then(|v| v.as_str()) {
            return Err(error.to_string());
        }
        let lines = parsed
            .get("lines")
            .and_then(|v| v.as_array())
            .map(|items| items.as_slice())
            .unwrap_or(&[])
            .iter()
            .filter_map(|v| serde_json::from_value::<OcrLine>(v.clone()).ok())
            .collect::<Vec<_>>();
        Ok(lines)
    }

    #[cfg(not(windows))]
    {
        let _ = png_path;
        Err("Windows OCR is only available on Windows".to_string())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn non_windows_reports_no_platform_support() {
        #[cfg(not(windows))]
        assert!(ocr_png(Path::new("missing.png")).is_err());
    }
}
