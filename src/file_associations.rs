//! Desktop file-type association management for local video and audio playback.
//!
//! On macOS, Finder's "Open With" menu and LaunchServices require an app bundle with
//! `CFBundleDocumentTypes`. When running as a standalone binary (e.g. `target/release/nostube`),
//! this module creates a lightweight launcher bundle at `~/Applications/nostube.app` that
//! symlinks `Contents/MacOS/nostube` to the current executable and registers it with
//! `lsregister`. Document types use `LSHandlerRank = Alternate` so registering never
//! hijacks the user's default video player unless they explicitly opt in per format.

use std::path::{Path, PathBuf};

/// Whether desktop file association controls are supported on this platform.
pub(crate) const SUPPORTED: bool = cfg!(target_os = "macos");

/// Bundle identifier matching `assets/Info.plist`.
pub(crate) const BUNDLE_ID: &str = "be.nostu.native";

/// Fallback default handler when restoring a format whose previous handler wasn't recorded.
#[cfg(target_os = "macos")]
const FALLBACK_DEFAULT_HANDLER: &str = "com.apple.QuickTimePlayerX";
#[cfg(target_os = "macos")]
const FALLBACK_AUDIO_HANDLER: &str = "com.apple.Music";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum MediaFormat {
    Mp4,
    Mov,
    Mkv,
    Mp3,
    Flac,
    M4a,
    Ogg,
    Wav,
    Aiff,
}

impl MediaFormat {
    pub(crate) const ALL: &'static [MediaFormat] = &[
        Self::Mp4,
        Self::Mov,
        Self::Mkv,
        Self::Mp3,
        Self::Flac,
        Self::M4a,
        Self::Ogg,
        Self::Wav,
        Self::Aiff,
    ];

    pub(crate) fn ext(self) -> &'static str {
        self.extensions()[0]
    }

    /// Every extension the format goes by, the usual one first.
    pub(crate) fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Mp4 => &["mp4"],
            Self::Mov => &["mov"],
            Self::Mkv => &["mkv"],
            Self::Mp3 => &["mp3"],
            Self::Flac => &["flac"],
            Self::M4a => &["m4a"],
            // macOS knows these three as one type.
            Self::Ogg => &["ogg", "oga", "opus"],
            Self::Wav => &["wav"],
            Self::Aiff => &["aiff", "aif"],
        }
    }

    pub(crate) fn is_audio(self) -> bool {
        self.mime_type().starts_with("audio/")
    }

    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn uti(self) -> &'static str {
        match self {
            Self::Mp4 => "public.mpeg-4",
            Self::Mov => "com.apple.quicktime-movie",
            Self::Mkv => "org.matroska.mkv",
            Self::Mp3 => "public.mp3",
            Self::Flac => "org.xiph.flac",
            Self::M4a => "com.apple.m4a-audio",
            Self::Ogg => "org.xiph.ogg-audio",
            Self::Wav => "com.microsoft.waveform-audio",
            Self::Aiff => "public.aiff-audio",
        }
    }

    pub(crate) fn type_name(self) -> &'static str {
        match self {
            Self::Mp4 => "MPEG-4 Video",
            Self::Mov => "QuickTime Movie",
            Self::Mkv => "Matroska Video",
            Self::Mp3 => "MP3 Audio",
            Self::Flac => "FLAC Audio",
            Self::M4a => "MPEG-4 Audio",
            Self::Ogg => "Ogg Audio",
            Self::Wav => "WAV Audio",
            Self::Aiff => "AIFF Audio",
        }
    }

    pub(crate) fn mime_type(self) -> &'static str {
        match self {
            Self::Mp4 => "video/mp4",
            Self::Mov => "video/quicktime",
            Self::Mkv => "video/x-matroska",
            Self::Mp3 => "audio/mpeg",
            Self::Flac => "audio/flac",
            Self::M4a => "audio/mp4",
            Self::Ogg => "audio/ogg",
            Self::Wav => "audio/wav",
            Self::Aiff => "audio/aiff",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Mp4 => ".mp4",
            Self::Mov => ".mov",
            Self::Mkv => ".mkv",
            Self::Mp3 => ".mp3",
            Self::Flac => ".flac",
            Self::M4a => ".m4a",
            Self::Ogg => ".ogg",
            Self::Wav => ".wav",
            Self::Aiff => ".aiff",
        }
    }

    pub(crate) fn from_extension(ext: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|format| {
            format
                .extensions()
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
    }
}

/// Returns the MIME type for known local video and audio extensions.
pub(crate) fn mime_type_for_path(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    if let Some(fmt) = MediaFormat::from_extension(ext) {
        return Some(fmt.mime_type());
    }
    match ext.to_ascii_lowercase().as_str() {
        "m4v" => Some("video/x-m4v"),
        "webm" => Some("video/webm"),
        "avi" => Some("video/x-msvideo"),
        "ogv" => Some("video/ogg"),
        "aac" => Some("audio/aac"),
        _ => None,
    }
}

/// Returns `true` if `path` has a supported video or audio file extension.
pub(crate) fn is_playable_path(path: &Path) -> bool {
    mime_type_for_path(path).is_some()
}

pub(crate) fn is_audio_path(path: &Path) -> bool {
    mime_type_for_path(path).is_some_and(|mime| mime.starts_with("audio/"))
}

/// Snapshot of current desktop registration and default-handler status.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AssociationStatus {
    pub(crate) registered: bool,
    pub(crate) bundle_path: Option<PathBuf>,
    pub(crate) managed_bundle: bool,
    /// One entry per [`MediaFormat::ALL`].
    pub(crate) defaults: [bool; MediaFormat::ALL.len()],
}

impl AssociationStatus {
    pub(crate) fn is_default(&self, format: MediaFormat) -> bool {
        MediaFormat::ALL
            .iter()
            .position(|known| *known == format)
            .is_some_and(|at| self.defaults[at])
    }
}

/// Builds the `Info.plist` XML for the macOS launcher bundle.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn render_info_plist(version: &str) -> String {
    let mut doc_types = String::new();
    for fmt in MediaFormat::ALL {
        doc_types.push_str(&format!(
            "        <dict>\n\
             \x20           <key>CFBundleTypeName</key>\n\
             \x20           <string>{}</string>\n\
             \x20           <key>CFBundleTypeRole</key>\n\
             \x20           <string>Viewer</string>\n\
             \x20           <key>LSHandlerRank</key>\n\
             \x20           <string>Alternate</string>\n\
             \x20           <key>CFBundleTypeExtensions</key>\n\
             \x20           <array>\n\
             {}\
             \x20           </array>\n\
             \x20           <key>LSItemContentTypes</key>\n\
             \x20           <array>\n\
             \x20               <string>{}</string>\n\
             \x20           </array>\n\
             \x20       </dict>\n",
            fmt.type_name(),
            fmt.extensions()
                .iter()
                .map(|ext| format!("                <string>{ext}</string>\n"))
                .collect::<String>(),
            fmt.uti()
        ));
    }

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
             <key>CFBundleName</key>\n\
             <string>nostube</string>\n\
             <key>CFBundleDisplayName</key>\n\
             <string>nostube</string>\n\
             <key>CFBundleIdentifier</key>\n\
             <string>{BUNDLE_ID}</string>\n\
             <key>CFBundleVersion</key>\n\
             <string>{version}</string>\n\
             <key>CFBundleShortVersionString</key>\n\
             <string>{version}</string>\n\
             <key>CFBundleExecutable</key>\n\
             <string>nostube</string>\n\
             <key>CFBundleIconFile</key>\n\
             <string>nostube.icns</string>\n\
             <key>CFBundlePackageType</key>\n\
             <string>APPL</string>\n\
             <key>NSHighResolutionCapable</key>\n\
             <true/>\n\
             <key>CFBundleDocumentTypes</key>\n\
             <array>\n\
         {doc_types}\
             </array>\n\
         </dict>\n\
         </plist>\n"
    )
}

/// Reads current registration and default-handler state from the OS.
pub(crate) fn status() -> AssociationStatus {
    #[cfg(target_os = "macos")]
    return macos::status();
    #[cfg(not(target_os = "macos"))]
    AssociationStatus::default()
}

/// Registers Nostube with the desktop ("Open With" / LaunchServices) without changing defaults.
pub(crate) fn register_app() -> anyhow::Result<PathBuf> {
    #[cfg(target_os = "macos")]
    return macos::register_app();
    #[cfg(not(target_os = "macos"))]
    anyhow::bail!("file associations are not supported on this platform")
}

/// Removes the managed `~/Applications/nostube.app` launcher bundle and unregisters it.
pub(crate) fn unregister_app() -> anyhow::Result<()> {
    #[cfg(target_os = "macos")]
    return macos::unregister_app();
    #[cfg(not(target_os = "macos"))]
    anyhow::bail!("file associations are not supported on this platform")
}

/// Returns the current default viewer bundle ID for `format` (macOS only).
pub(crate) fn current_default_handler(format: MediaFormat) -> Option<String> {
    #[cfg(target_os = "macos")]
    return macos::current_default_handler(format);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = format;
        None
    }
}

/// Sets `BUNDLE_ID` as the default viewer for `format`.
pub(crate) fn set_as_default(format: MediaFormat) -> anyhow::Result<()> {
    #[cfg(target_os = "macos")]
    return macos::set_default_handler(format, BUNDLE_ID);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = format;
        anyhow::bail!("file associations are not supported on this platform")
    }
}

/// Restores a previously saved default viewer bundle ID (or QuickTime Player as fallback).
pub(crate) fn restore_default(format: MediaFormat, previous: Option<&str>) -> anyhow::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let target = previous
            .filter(|id| !id.is_empty() && !id.eq_ignore_ascii_case(BUNDLE_ID))
            .unwrap_or(if format.is_audio() {
                FALLBACK_AUDIO_HANDLER
            } else {
                FALLBACK_DEFAULT_HANDLER
            });
        macos::set_default_handler(format, target)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (format, previous);
        anyhow::bail!("file associations are not supported on this platform")
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use std::ffi::{CStr, CString, c_char, c_void};
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::process::Command;

    const LSREGISTER_BIN: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
    const K_LS_ROLES_VIEWER: u32 = 0x0000_0002;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    type CFStringRef = *const c_void;
    type CFTypeRef = *const c_void;
    type OSStatus = i32;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            c_str: *const c_char,
            encoding: u32,
        ) -> CFStringRef;
        fn CFStringGetCString(
            the_string: CFStringRef,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: u32,
        ) -> u8;
        fn CFRelease(cf: CFTypeRef);
    }

    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn LSCopyDefaultRoleHandlerForContentType(
            in_content_type: CFStringRef,
            in_role: u32,
        ) -> CFStringRef;
        fn LSSetDefaultRoleHandlerForContentType(
            in_content_type: CFStringRef,
            in_role: u32,
            in_handler_bundle_id: CFStringRef,
        ) -> OSStatus;
    }

    fn make_cf_string(s: &str) -> Option<CFStringRef> {
        let c = CString::new(s).ok()?;
        let ptr = unsafe {
            CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), K_CF_STRING_ENCODING_UTF8)
        };
        if ptr.is_null() { None } else { Some(ptr) }
    }

    fn cf_string_to_rust(cf: CFStringRef) -> Option<String> {
        if cf.is_null() {
            return None;
        }
        let mut buf = [0i8; 512];
        let ok = unsafe {
            CFStringGetCString(
                cf,
                buf.as_mut_ptr(),
                buf.len() as isize,
                K_CF_STRING_ENCODING_UTF8,
            )
        };
        if ok == 0 {
            return None;
        }
        let cstr = unsafe { CStr::from_ptr(buf.as_ptr()) };
        cstr.to_str().ok().map(str::to_string)
    }

    pub(super) fn current_default_handler(format: MediaFormat) -> Option<String> {
        let uti = make_cf_string(format.uti())?;
        let handler = unsafe { LSCopyDefaultRoleHandlerForContentType(uti, K_LS_ROLES_VIEWER) };
        unsafe { CFRelease(uti) };
        if handler.is_null() {
            return None;
        }
        let result = cf_string_to_rust(handler);
        unsafe { CFRelease(handler) };
        result
    }

    pub(super) fn set_default_handler(format: MediaFormat, bundle_id: &str) -> anyhow::Result<()> {
        let uti = make_cf_string(format.uti())
            .ok_or_else(|| anyhow::anyhow!("failed to allocate UTI string"))?;
        let id = make_cf_string(bundle_id).ok_or_else(|| {
            unsafe { CFRelease(uti) };
            anyhow::anyhow!("failed to allocate bundle ID string")
        })?;
        let status = unsafe { LSSetDefaultRoleHandlerForContentType(uti, K_LS_ROLES_VIEWER, id) };
        unsafe {
            CFRelease(id);
            CFRelease(uti);
        }
        if status != 0 {
            anyhow::bail!(
                "LaunchServices failed to set handler for {} (OSStatus {status})",
                format.label()
            );
        }
        Ok(())
    }

    /// If the executable lives inside `Foo.app/Contents/MacOS/<exe>`, returns `Foo.app`.
    fn current_app_bundle() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        let macos_dir = exe.parent()?;
        if macos_dir.file_name()? != "MacOS" {
            return None;
        }
        let contents_dir = macos_dir.parent()?;
        if contents_dir.file_name()? != "Contents" {
            return None;
        }
        let app_dir = contents_dir.parent()?;
        if app_dir.extension()? != "app" {
            return None;
        }
        Some(app_dir.to_path_buf())
    }

    fn managed_bundle_path() -> anyhow::Result<PathBuf> {
        let home = std::env::var_os("HOME")
            .ok_or_else(|| anyhow::anyhow!("HOME environment variable not set"))?;
        Ok(PathBuf::from(home).join("Applications").join("nostube.app"))
    }

    fn is_bundle_registered(path: &Path) -> bool {
        path.join("Contents").join("Info.plist").is_file()
    }

    pub(super) fn status() -> AssociationStatus {
        let defaults = std::array::from_fn(|at| {
            current_default_handler(MediaFormat::ALL[at])
                .is_some_and(|id| id.eq_ignore_ascii_case(BUNDLE_ID))
        });

        if let Some(bundle) = current_app_bundle() {
            return AssociationStatus {
                registered: is_bundle_registered(&bundle),
                bundle_path: Some(bundle),
                managed_bundle: false,
                defaults,
            };
        }

        if let Ok(managed) = managed_bundle_path()
            && is_bundle_registered(&managed)
        {
            return AssociationStatus {
                registered: true,
                bundle_path: Some(managed),
                managed_bundle: true,
                defaults,
            };
        }

        AssociationStatus {
            registered: false,
            bundle_path: None,
            managed_bundle: false,
            defaults,
        }
    }

    fn find_icns_source(exe: &Path) -> Option<PathBuf> {
        // When running from target/{debug,release}/nostube, repo root is ../../
        let candidates = [
            exe.parent()
                .and_then(Path::parent)
                .and_then(Path::parent)
                .map(|root| root.join("assets").join("nostube.icns")),
            Some(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("assets")
                    .join("nostube.icns"),
            ),
        ];
        candidates.into_iter().flatten().find(|p| p.is_file())
    }

    fn run_lsregister(flag: &str, bundle: &Path) -> anyhow::Result<()> {
        let output = Command::new(LSREGISTER_BIN)
            .arg(flag)
            .arg(bundle)
            .output()?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("lsregister {flag} failed: {}", stderr.trim());
        }
        Ok(())
    }

    pub(super) fn register_app() -> anyhow::Result<PathBuf> {
        if let Some(bundle) = current_app_bundle() {
            run_lsregister("-f", &bundle)?;
            return Ok(bundle);
        }

        let exe = std::env::current_exe()?;
        let bundle = managed_bundle_path()?;
        let contents = bundle.join("Contents");
        let macos_dir = contents.join("MacOS");
        let resources_dir = contents.join("Resources");

        fs::create_dir_all(&macos_dir)?;
        fs::create_dir_all(&resources_dir)?;

        let info_plist = render_info_plist(env!("CARGO_PKG_VERSION"));
        fs::write(contents.join("Info.plist"), info_plist)?;

        let link_path = macos_dir.join("nostube");
        if link_path.exists() || link_path.symlink_metadata().is_ok() {
            let _ = fs::remove_file(&link_path);
        }
        symlink(&exe, &link_path)?;

        if let Some(icns_src) = find_icns_source(&exe) {
            let _ = fs::copy(icns_src, resources_dir.join("nostube.icns"));
        }

        run_lsregister("-f", &bundle)?;
        Ok(bundle)
    }

    pub(super) fn unregister_app() -> anyhow::Result<()> {
        let bundle = managed_bundle_path()?;
        if !bundle.exists() {
            return Ok(());
        }
        let _ = run_lsregister("-u", &bundle);
        fs::remove_dir_all(&bundle)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_extensions_case_insensitively() {
        assert_eq!(MediaFormat::from_extension("mp4"), Some(MediaFormat::Mp4));
        assert_eq!(MediaFormat::from_extension("MOV"), Some(MediaFormat::Mov));
        assert_eq!(MediaFormat::from_extension("Mkv"), Some(MediaFormat::Mkv));
        assert_eq!(MediaFormat::from_extension("txt"), None);

        assert!(is_playable_path(Path::new("/tmp/movie.mp4")));
        assert!(is_playable_path(Path::new("/tmp/clip.MOV")));
        assert!(is_playable_path(Path::new("/tmp/show.mkv")));
        assert!(is_playable_path(Path::new("/tmp/anim.webm")));
        assert!(!is_playable_path(Path::new("/tmp/notes.md")));
        assert!(!is_playable_path(Path::new("/tmp/noext")));
        assert!(is_audio_path(Path::new("/tmp/a.FLAC")));
        assert!(is_audio_path(Path::new("/tmp/a.opus")));
        assert!(!is_audio_path(Path::new("/tmp/movie.mp4")));
    }

    #[test]
    fn mime_type_matches_extension() {
        assert_eq!(mime_type_for_path(Path::new("a.mp4")), Some("video/mp4"));
        assert_eq!(
            mime_type_for_path(Path::new("a.mov")),
            Some("video/quicktime")
        );
        assert_eq!(
            mime_type_for_path(Path::new("a.mkv")),
            Some("video/x-matroska")
        );
        assert_eq!(mime_type_for_path(Path::new("a.jpg")), None);
    }

    #[test]
    fn info_plist_declares_alternate_handlers_for_all_formats() {
        let plist = render_info_plist("0.1.0");
        assert!(plist.contains(BUNDLE_ID));
        assert!(plist.contains("<string>Alternate</string>"));
        for fmt in MediaFormat::ALL {
            for ext in fmt.extensions() {
                assert!(plist.contains(&format!("<string>{ext}</string>")));
            }
            assert!(plist.contains(&format!("<string>{}</string>", fmt.uti())));
        }
    }
}
