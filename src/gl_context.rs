// OpenGL context creation and version checks shared by both windows.
//
// imgui-glow-renderer (>=0.13) needs OpenGL 3.0+ (or OpenGL ES 2.0+): it
// reads GL_SHADING_LANGUAGE_VERSION (0x8B8C) while building its shaders,
// and glow panics if that string is null, which is what happens on the
// OpenGL 1.1 context Windows gives basic display adapters (the default in
// VMs without a 3D-capable guest driver). Probe the version with raw
// `glGetString` calls before constructing glow so that case exits with an
// actionable message instead of that panic.

use std::{
    ffi::{c_void, CStr},
    fmt, process,
};

use glutin::{
    context::{ContextApi, ContextAttributesBuilder, GlProfile, Version},
    display::GlDisplay,
    error::Error,
};
use raw_window_handle::RawWindowHandle;

const GL_VERSION: u32 = 0x1F02;
type GlGetStringFn = unsafe extern "system" fn(u32) -> *const u8;

/// An OpenGL/OpenGL ES version parsed from the driver's `GL_VERSION` string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlVersion {
    pub major: u16,
    pub minor: u16,
    pub is_gles: bool,
    raw: String,
}

impl GlVersion {
    pub fn parse(raw: &str) -> Self {
        let (version_string, is_gles) = raw
            .strip_prefix("OpenGL ES ")
            .map_or_else(|| (raw, false), |version| (version, true));
        let mut parts = version_string.split(|c: char| !c.is_numeric());
        let major = parts.next().unwrap_or("0").parse().unwrap_or(0);
        let minor = parts.next().unwrap_or("0").parse().unwrap_or(0);
        Self {
            major,
            minor,
            is_gles,
            raw: raw.to_string(),
        }
    }

    /// Minimum the ImGui glow renderer can work with.
    pub fn is_supported(&self) -> bool {
        if self.is_gles {
            self.major >= 2
        } else {
            self.major >= 3
        }
    }
}

impl fmt::Display for GlVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.raw.is_empty() {
            write!(f, "{}.{}", self.major, self.minor)
        } else {
            f.write_str(&self.raw)
        }
    }
}

/// Read `GL_VERSION` through a proc-address loader (e.g. glutin's), without
/// involving glow. Returns `None` if `glGetString` is unavailable or fails.
pub fn probe_version<F>(mut loader: F) -> Option<GlVersion>
where
    F: FnMut(&CStr) -> *const c_void,
{
    let proc = loader(c"glGetString");
    if proc.is_null() {
        return None;
    }
    // SAFETY: `proc` came from the GL loader for `glGetString`, whose ABI is
    // a `GLenum -> const GLubyte*` function (stdcall on 32-bit Windows).
    let get_string: GlGetStringFn =
        unsafe { std::mem::transmute::<*const c_void, GlGetStringFn>(proc) };
    let raw_ptr = unsafe { get_string(GL_VERSION) };
    if raw_ptr.is_null() {
        return None;
    }
    // SAFETY: a non-null `glGetString(GL_VERSION)` result is a NUL-terminated
    // static string owned by the driver.
    let raw = unsafe { CStr::from_ptr(raw_ptr.cast::<std::os::raw::c_char>()) }
        .to_string_lossy()
        .into_owned();
    Some(GlVersion::parse(&raw))
}

/// Probe the current context's version, exiting with an explanation if it is
/// too old for the ImGui renderer. Call only with a context current.
pub fn require_supported_version<F>(loader: F) -> GlVersion
where
    F: FnMut(&CStr) -> *const c_void,
{
    match probe_version(loader) {
        Some(version) if version.is_supported() => version,
        detected => {
            eprintln!("{}", unsupported_message(detected.as_ref()));
            process::exit(1);
        }
    }
}

/// Whether the canvas must bypass the OpenGL swap chain and be
/// presented as a layered window instead.
///
/// Consumer AMD Radeon drivers (Adrenalin 23.10+) force their
/// DXGI-backed swap chain opaque: a cleared pixel with alpha 0 comes
/// back as opaque black, so a `transparent(true)` WGL window shows a
/// black fullscreen background behind the panels. AMD confirms
/// `WGL_TRANSPARENT_ARB` formats are only offered on workstation
/// cards (GPUOpen-Drivers/AMD-Gfx-Drivers#29), and `wglChoosePixelFormatARB`
/// ignores that attribute anyway, so no pixel-format choice fixes it.
/// The marker layer already avoids the swap chain entirely (readback plus
/// `UpdateLayeredWindow` per-pixel alpha) and works on AMD; the
/// canvas uses the same present path when this returns true. Other
/// vendors composite the WGL framebuffer alpha correctly and keep
/// the fast swap-present.
pub fn needs_layered_present(vendor: &str, renderer: &str) -> bool {
    let vendor = vendor.to_ascii_lowercase();
    let renderer = renderer.to_ascii_lowercase();
    vendor.contains("amd")
        || vendor.contains("ati technologies")
        || vendor.contains("advanced micro devices")
        || renderer.contains("amd")
        || renderer.contains("radeon")
}

pub fn unsupported_message(detected: Option<&GlVersion>) -> String {
    let found = detected
        .map(|version| version.to_string())
        .unwrap_or_else(|| "unknown version".to_string());
    format!(
        "HUNGER Overlay needs OpenGL 3.0 or newer, but this system only \
         provides OpenGL {found}.\n\n\
         The ImGui renderer cannot use older contexts such as the OpenGL 1.1 \
         context Windows supplies for basic display adapters.\n\n\
         If this is a VM, either give the guest a 3D-capable driver (GPU \
         passthrough, or a hypervisor 3D driver exposing OpenGL 3.x) or use \
         Mesa3D software rendering: copy Mesa's x64 opengl32.dll next to the \
         executable (for `cargo run`, target\\debug\\opengl32.dll), or set \
         GLUTIN_WGL_OPENGL_DLL to its full path, then run again. Note that \
         changing a Proxmox VGA model to virtio-gpu/QXL/SPICE on its own \
         usually still leaves a Windows guest on the OpenGL 1.1 basic driver."
    )
}

/// Create a context, preferring 3.3 core and falling back to the renderer's
/// minimum, 3.0 compatibility. Some VM guest drivers (e.g. VirtualBox 3D)
/// expose 3.0 but not 3.3 core; glutin's default request would fail there.
/// On drivers without `WGL_ARB_create_context` every attempt yields the
/// legacy 1.1 context instead, which `require_supported_version` rejects.
pub fn create_context_with_fallbacks<D: GlDisplay>(
    display: &D,
    config: &D::Config,
    raw_window: RawWindowHandle,
) -> Result<D::NotCurrentContext, Error> {
    const ATTEMPTS: [(GlProfile, Version); 2] = [
        (GlProfile::Core, Version::new(3, 3)),
        (GlProfile::Compatibility, Version::new(3, 0)),
    ];
    let mut last_error = None;
    for (profile, version) in ATTEMPTS {
        let attributes = ContextAttributesBuilder::new()
            .with_profile(profile)
            .with_context_api(ContextApi::OpenGl(Some(version)))
            .build(Some(raw_window));
        // SAFETY: `raw_window` is the window `config` was created for.
        match unsafe { display.create_context(config, &attributes) } {
            Ok(context) => return Ok(context),
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.expect("at least one context attempt"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_desktop_version_strings() {
        let version = GlVersion::parse("4.6.0 NVIDIA 465.27");
        assert_eq!(
            (version.major, version.minor, version.is_gles),
            (4, 6, false)
        );
        assert!(version.is_supported());

        let version = GlVersion::parse("3.0.0");
        assert_eq!((version.major, version.minor), (3, 0));
        assert!(version.is_supported());
    }

    #[test]
    fn rejects_the_vm_basic_display_adapter_version() {
        let version = GlVersion::parse("1.1.0");
        assert_eq!((version.major, version.minor), (1, 1));
        assert!(!version.is_supported());
    }

    #[test]
    fn parses_opengl_es_version_strings() {
        let version = GlVersion::parse("OpenGL ES 3.2 NVIDIA 465.27");
        assert_eq!(
            (version.major, version.minor, version.is_gles),
            (3, 2, true)
        );
        assert!(version.is_supported());
        assert!(!GlVersion::parse("OpenGL ES 1.1").is_supported());
    }

    #[test]
    fn probe_reads_version_through_the_loader() {
        unsafe extern "system" fn fake_gl_get_string(_name: u32) -> *const u8 {
            c"1.1.0".as_ptr().cast::<u8>()
        }
        let version = probe_version(|name| {
            assert_eq!(name, c"glGetString");
            fake_gl_get_string as *const c_void
        })
        .expect("fake loader should yield a version");
        assert_eq!((version.major, version.minor), (1, 1));
        assert!(!version.is_supported());
    }

    #[test]
    fn probe_returns_none_without_gl_get_string() {
        assert!(probe_version(|_| std::ptr::null()).is_none());
    }

    #[test]
    fn layered_present_is_for_amd_vendors_only() {
        // Consumer Radeon on Windows: vendor "ATI Technologies Inc.",
        // renderer "AMD Radeon RX 7900 XT" (also newer "Radeon ...").
        assert!(needs_layered_present(
            "ATI Technologies Inc.",
            "AMD Radeon RX 7900 XT"
        ));
        assert!(needs_layered_present("", "Radeon RX 5700 XT"));
        assert!(needs_layered_present("amd", ""));
        // Vendors whose WGL swap chain composites alpha correctly.
        assert!(!needs_layered_present(
            "NVIDIA Corporation",
            "NVIDIA GeForce RTX 4060"
        ));
        assert!(!needs_layered_present("Intel", "Intel(R) UHD Graphics"));
        assert!(!needs_layered_present("Mesa", "llvmpipe"));
        assert!(!needs_layered_present("", ""));
    }

    #[test]
    fn unsupported_message_names_the_found_version_and_the_vm_options() {
        let message = unsupported_message(Some(&GlVersion::parse("1.1.0")));
        assert!(message.contains("1.1.0"), "{message}");
        assert!(message.contains("OpenGL 3.0"), "{message}");
        assert!(message.contains("Mesa3D"), "{message}");
        assert!(message.contains("GLUTIN_WGL_OPENGL_DLL"), "{message}");
        assert!(message.contains("Proxmox"), "{message}");
    }
}
