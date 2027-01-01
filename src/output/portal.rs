//! Portal-based text output via a persistent XDG RemoteDesktop session.
//!
//! Like `eitype`, this types through the XDG RemoteDesktop portal, so it works
//! on compositors that lack the virtual-keyboard protocol (KDE Plasma 6,
//! GNOME) and needs no uinput / `input` group. Unlike `eitype`, it opens ONE
//! portal session and holds it for the whole process instead of registering a
//! fresh session on every call. On KDE that removes the per-call
//! re-registration that flickers the tray indicator and adds latency during
//! streaming dictation.
//!
//! We speak the portal protocol directly over zbus (the same D-Bus stack the
//! MPRIS code uses) rather than pulling a wrapper crate. Injection uses
//! `NotifyKeyboardKeysym` with Unicode keysyms. On KDE Plasma and wlroots
//! portals this is layout-independent: the codepoint is sent directly and no
//! XKB layout/variant handling is needed (unlike eitype/dotool). On GNOME
//! Wayland (mutter), `NotifyKeyboardKeysym` only maps keysyms present in the
//! active XKB layout group and silently drops unmapped characters while still
//! returning `Ok(())`. Before typing on GNOME we check the active layout (via
//! GSettings and `libxkbcommon`) and fail cleanly if any character cannot be
//! produced so the fallback chain can hand the full text to the next driver.
//!
//! First use shows a one-time compositor consent dialog. A persisted restore
//! token keeps subsequent daemon starts silent until the grant is revoked.
//!
//! Requires the `portal` cargo feature.

use super::TextOutput;
use crate::error::OutputError;
use futures_util::StreamExt;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_void, CString};
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::Mutex;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, Proxy};

const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const RD_IFACE: &str = "org.freedesktop.portal.RemoteDesktop";
const REQUEST_IFACE: &str = "org.freedesktop.portal.Request";

/// RemoteDesktop DeviceType bitmask (per the portal spec): 1 = KEYBOARD.
const DEVICE_KEYBOARD: u32 = 1;
/// SelectDevices persist_mode: keep the grant until explicitly revoked.
const PERSIST_UNTIL_REVOKED: u32 = 2;

const KEY_RELEASED: u32 = 0;
const KEY_PRESSED: u32 = 1;

/// X11/xkbcommon keysyms for the named keys we emit directly.
const KEYSYM_RETURN: i32 = 0xFF0D;
const KEYSYM_SHIFT_L: i32 = 0xFFE1;

/// A consented, live RemoteDesktop session: the D-Bus connection it was created
/// on (the portal binds the session to this connection) plus the session's
/// object path.
struct PortalSession {
    conn: Connection,
    session: OwnedObjectPath,
}

/// Process-global cache. The batch output path in `daemon.rs` rebuilds the
/// driver chain per transcription, so a session stored in the driver struct
/// would be re-handshaked every utterance. Caching here keeps one warm session
/// for the whole process, opened lazily on first use.
fn session_cell() -> &'static Mutex<Option<PortalSession>> {
    static CELL: OnceLock<Mutex<Option<PortalSession>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(None))
}

/// Unique per-process handle tokens without needing a randomness crate.
fn next_token(prefix: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}{}_{}", std::process::id(), n)
}

fn restore_token_path() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/tmp".into())).join(".cache")
        });
    base.join("voxtype").join("portal-restore.token")
}

fn read_restore_token() -> Option<String> {
    let token = std::fs::read_to_string(restore_token_path()).ok()?;
    let token = token.trim().to_string();
    (!token.is_empty()).then_some(token)
}

fn save_restore_token(token: &str) {
    let path = restore_token_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::write(&path, token).is_ok() {
        // Bearer credential: keep other users out. This does nothing against
        // other processes running as the same user.
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
}

/// Run a portal method that answers asynchronously via a `Response` signal.
///
/// Portal calls (CreateSession/SelectDevices/Start) return immediately with a
/// request handle and deliver their real result later on the
/// `org.freedesktop.portal.Request.Response` signal. We predict the request
/// object path from our unique bus name and the `handle_token`, subscribe
/// BEFORE issuing the call (so we cannot miss the signal), then await it.
///
/// `call_fut` is the (not-yet-awaited) method-call future; futures are lazy, so
/// creating it in the caller does not send the message until we await it here.
async fn await_response(
    conn: &Connection,
    handle_token: &str,
    call_fut: impl Future<Output = zbus::Result<OwnedObjectPath>>,
) -> Result<HashMap<String, OwnedValue>, OutputError> {
    let unique = conn
        .unique_name()
        .ok_or_else(|| OutputError::PortalFailed("no unique bus name".to_string()))?;
    let sender = unique.as_str().trim_start_matches(':').replace('.', "_");
    let request_path = format!("/org/freedesktop/portal/desktop/request/{sender}/{handle_token}");

    let request = Proxy::new(conn, PORTAL_DEST, request_path, REQUEST_IFACE)
        .await
        .map_err(|e| OutputError::PortalFailed(format!("request proxy: {e}")))?;
    let mut responses = request
        .receive_signal("Response")
        .await
        .map_err(|e| OutputError::PortalFailed(format!("subscribe Response: {e}")))?;

    call_fut
        .await
        .map_err(|e| OutputError::PortalFailed(format!("portal call: {e}")))?;

    let message = responses
        .next()
        .await
        .ok_or_else(|| OutputError::PortalFailed("no Response signal".to_string()))?;
    let (code, results): (u32, HashMap<String, OwnedValue>) = message
        .body()
        .deserialize()
        .map_err(|e| OutputError::PortalFailed(format!("decode Response: {e}")))?;
    if code != 0 {
        return Err(OutputError::PortalFailed(format!(
            "portal request denied (code {code})"
        )));
    }
    Ok(results)
}

fn get_string(results: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    results
        .get(key)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| String::try_from(v).ok())
}

fn get_u32(results: &HashMap<String, OwnedValue>, key: &str) -> Option<u32> {
    results.get(key).and_then(|v| u32::try_from(v).ok())
}

/// Open a fresh RemoteDesktop keyboard session: create -> select keyboard
/// (persist, presenting a cached restore token if any) -> start. Shows the
/// compositor consent dialog on first use; the persisted restore token keeps
/// later runs silent.
async fn open_session() -> Result<PortalSession, OutputError> {
    let conn = Connection::session()
        .await
        .map_err(|e| OutputError::PortalFailed(format!("connect to session bus: {e}")))?;
    let rd = Proxy::new(&conn, PORTAL_DEST, PORTAL_PATH, RD_IFACE)
        .await
        .map_err(|e| OutputError::PortalFailed(format!("remote desktop proxy: {e}")))?;

    // CreateSession
    let token = next_token("wtc");
    let session_token = next_token("wts");
    let mut options: HashMap<&str, Value> = HashMap::new();
    options.insert("handle_token", Value::from(token.as_str()));
    options.insert("session_handle_token", Value::from(session_token.as_str()));
    let results = await_response(
        &conn,
        &token,
        rd.call::<_, _, OwnedObjectPath>("CreateSession", &(options,)),
    )
    .await?;
    let session_str = get_string(&results, "session_handle").ok_or_else(|| {
        OutputError::PortalFailed("CreateSession returned no session_handle".into())
    })?;
    let session = OwnedObjectPath::try_from(session_str)
        .map_err(|e| OutputError::PortalFailed(format!("bad session path: {e}")))?;

    // SelectDevices (keyboard, persist, present cached restore token if any)
    let token = next_token("wtd");
    let cached = read_restore_token();
    let mut options: HashMap<&str, Value> = HashMap::new();
    options.insert("handle_token", Value::from(token.as_str()));
    options.insert("types", Value::from(DEVICE_KEYBOARD));
    options.insert("persist_mode", Value::from(PERSIST_UNTIL_REVOKED));
    if let Some(ref restore) = cached {
        options.insert("restore_token", Value::from(restore.as_str()));
    }
    await_response(
        &conn,
        &token,
        rd.call::<_, _, OwnedObjectPath>("SelectDevices", &(session.as_ref(), options)),
    )
    .await?;

    // Start
    let token = next_token("wtst");
    let mut options: HashMap<&str, Value> = HashMap::new();
    options.insert("handle_token", Value::from(token.as_str()));
    let results = await_response(
        &conn,
        &token,
        rd.call::<_, _, OwnedObjectPath>("Start", &(session.as_ref(), "", options)),
    )
    .await?;

    // The portal echoes the granted device bitmask as "devices". If the
    // keyboard bit is absent, NotifyKeyboardKeysym would be refused.
    let granted = get_u32(&results, "devices").unwrap_or(0);
    if granted & DEVICE_KEYBOARD == 0 {
        return Err(OutputError::PortalFailed(
            "compositor granted a keyboard-less session".to_string(),
        ));
    }
    if let Some(restore) = get_string(&results, "restore_token") {
        save_restore_token(&restore);
    }

    tracing::info!("portal: RemoteDesktop keyboard session started");
    Ok(PortalSession { conn, session })
}

/// Map a Unicode scalar to an X11/xkbcommon keysym. ASCII and Latin-1 printable
/// ranges map directly; everything else uses the 0x01000000 Unicode-keysym
/// convention.
fn keysym_for_char(ch: char) -> i32 {
    let cp = ch as u32;
    let sym = if (0x20..=0x7E).contains(&cp) || (0xA0..=0xFF).contains(&cp) {
        cp
    } else {
        0x0100_0000 + cp
    };
    sym as i32
}

/// Keysym that [`PortalOutput::type_str`] actually emits for `ch`.
fn emitted_keysym(ch: char) -> i32 {
    if ch == '\n' {
        KEYSYM_RETURN
    } else {
        keysym_for_char(ch)
    }
}

/// Whether `XDG_CURRENT_DESKTOP` (colon-separated) names GNOME.
fn is_gnome_desktop(current_desktop: Option<&str>) -> bool {
    current_desktop.is_some_and(|desktop| {
        desktop
            .split(':')
            .any(|component| component.eq_ignore_ascii_case("gnome"))
    })
}

/// Printable ASCII plus newline: safe to pass to GNOME when the active XKB
/// layout could not be queried or compiled.
fn is_gnome_unverified_safe_ascii(ch: char) -> bool {
    ch == '\n' || matches!(ch as u32, 0x20..=0x7E)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct XkbLayout {
    layout: String,
    variant: String,
    options: String,
}

impl XkbLayout {
    fn display_name(&self) -> String {
        if self.variant.is_empty() {
            self.layout.clone()
        } else {
            format!("{}+{}", self.layout, self.variant)
        }
    }
}

#[derive(Debug, Clone)]
enum GnomeLayoutStatus {
    /// Active GNOME XKB layout compiled with `libxkbcommon`; holds every
    /// single-keysym mapping reachable in group 0.
    Verified {
        layout_label: String,
        keysyms: Arc<HashSet<u32>>,
    },
    /// Active layout could not be determined or compiled (missing `gsettings`,
    /// non-XKB input source such as IBus, or `libxkbcommon` unavailable).
    Unknown,
}

/// Extract quoted string literals (`'...'` or `"..."`) in order from a GVariant
/// snippet, handling backslash escapes.
fn extract_gvariant_strings(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\'' && c != '"' {
            continue;
        }
        let quote = c;
        let mut s = String::new();
        let mut closed = false;
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                if let Some(escaped) = chars.next() {
                    s.push(escaped);
                }
            } else if ch == quote {
                closed = true;
                break;
            } else {
                s.push(ch);
            }
        }
        if closed {
            out.push(s);
        }
    }
    out
}

/// Parse `gsettings get org.gnome.desktop.input-sources mru-sources` / `sources`
/// output (`a(ss)`), such as `[('xkb', 'de+nodeadkeys'), ('xkb', 'us')]` or `@a(ss) []`.
fn parse_gnome_input_sources(raw: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = raw;
    while let Some(open) = rest.find('(') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find(')') else {
            break;
        };
        let inner = &rest[..close];
        rest = &rest[close + 1..];
        let strings = extract_gvariant_strings(inner);
        if strings.len() == 2 {
            out.push((strings[0].clone(), strings[1].clone()));
        }
    }
    out
}

/// Parse `gsettings get org.gnome.desktop.input-sources xkb-options` (`as`).
fn parse_gnome_string_array(raw: &str) -> Vec<String> {
    extract_gvariant_strings(raw)
}

/// Parse `gsettings get org.gnome.desktop.input-sources current` (`uint32 N`).
fn parse_gnome_uint32(raw: &str) -> Option<usize> {
    let trimmed = raw.trim();
    let num = trimmed
        .strip_prefix("uint32")
        .map(str::trim)
        .unwrap_or(trimmed);
    num.parse::<usize>().ok()
}

/// Split a GNOME XKB source identifier (`"us"`, `"de+nodeadkeys"`, `"us+altgr-intl"`)
/// into `(layout, variant)`.
fn parse_xkb_source_id(id: &str) -> Option<(String, String)> {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.split_once('+') {
        Some((layout, variant)) if !layout.is_empty() => {
            Some((layout.to_string(), variant.to_string()))
        }
        Some(_) => None,
        None => Some((trimmed.to_string(), String::new())),
    }
}

/// Determine the active GNOME XKB `(layout, variant)` from GSettings outputs.
///
/// GNOME keeps the active source first in `mru-sources`. Before any layout
/// switch in a fresh session, `mru-sources` can be empty (`@a(ss) []`), in
/// which case `sources` (indexed by `current`, defaulting to 0) holds it.
/// Returns `None` if the active source is non-XKB (such as IBus) or missing.
fn select_active_gnome_xkb_source(
    mru_raw: Option<&str>,
    sources_raw: Option<&str>,
    current_raw: Option<&str>,
) -> Option<(String, String)> {
    let mru = mru_raw.map(parse_gnome_input_sources).unwrap_or_default();
    let active = if let Some(first) = mru.first() {
        first.clone()
    } else {
        let sources = sources_raw
            .map(parse_gnome_input_sources)
            .unwrap_or_default();
        if sources.is_empty() {
            return None;
        }
        let idx = current_raw
            .and_then(parse_gnome_uint32)
            .filter(|&i| i < sources.len())
            .unwrap_or(0);
        sources[idx].clone()
    };

    if active.0 != "xkb" {
        return None;
    }
    parse_xkb_source_id(&active.1)
}

#[repr(C)]
struct XkbRuleNames {
    rules: *const c_char,
    model: *const c_char,
    layout: *const c_char,
    variant: *const c_char,
    options: *const c_char,
}

/// `XKB_CONTEXT_NO_ENVIRONMENT_NAMES` from `<xkbcommon/xkbcommon.h>`.
const XKB_CONTEXT_NO_ENVIRONMENT_NAMES: u32 = 1 << 1;
/// `XKB_LOG_LEVEL_CRITICAL` from `<xkbcommon/xkbcommon.h>`.
const XKB_LOG_LEVEL_CRITICAL: u32 = 10;

struct XkbCommonLib {
    context_new: unsafe extern "C" fn(u32) -> *mut c_void,
    context_set_log_level: unsafe extern "C" fn(*mut c_void, u32),
    context_unref: unsafe extern "C" fn(*mut c_void),
    keymap_new_from_names:
        unsafe extern "C" fn(*mut c_void, *const XkbRuleNames, u32) -> *mut c_void,
    keymap_unref: unsafe extern "C" fn(*mut c_void),
    keymap_min_keycode: unsafe extern "C" fn(*mut c_void) -> u32,
    keymap_max_keycode: unsafe extern "C" fn(*mut c_void) -> u32,
    keymap_num_levels_for_key: unsafe extern "C" fn(*mut c_void, u32, u32) -> u32,
    keymap_key_get_syms_by_level:
        unsafe extern "C" fn(*mut c_void, u32, u32, u32, *mut *const u32) -> c_int,
}

// SAFETY: libxkbcommon functions operate on per-call contexts/keymaps with no
// unsynchronized shared state across threads.
unsafe impl Send for XkbCommonLib {}
unsafe impl Sync for XkbCommonLib {}

impl XkbCommonLib {
    fn load() -> Option<&'static Self> {
        static LIB: OnceLock<Option<XkbCommonLib>> = OnceLock::new();
        LIB.get_or_init(|| {
            // SAFETY: dlopen/dlsym on the system libxkbcommon.so.0 SONAME with
            // matching C ABI signatures from <xkbcommon/xkbcommon.h>. The
            // handle is intentionally kept loaded for the process lifetime.
            unsafe {
                let handle = libc::dlopen(c"libxkbcommon.so.0".as_ptr(), libc::RTLD_LAZY);
                if handle.is_null() {
                    return None;
                }
                macro_rules! load_sym {
                    ($name:literal, $ty:ty) => {{
                        let ptr = libc::dlsym(handle, $name.as_ptr());
                        if ptr.is_null() {
                            return None;
                        }
                        std::mem::transmute::<*mut c_void, $ty>(ptr)
                    }};
                }
                Some(Self {
                    context_new: load_sym!(
                        c"xkb_context_new",
                        unsafe extern "C" fn(u32) -> *mut c_void
                    ),
                    context_set_log_level: load_sym!(
                        c"xkb_context_set_log_level",
                        unsafe extern "C" fn(*mut c_void, u32)
                    ),
                    context_unref: load_sym!(
                        c"xkb_context_unref",
                        unsafe extern "C" fn(*mut c_void)
                    ),
                    keymap_new_from_names: load_sym!(
                        c"xkb_keymap_new_from_names",
                        unsafe extern "C" fn(*mut c_void, *const XkbRuleNames, u32) -> *mut c_void
                    ),
                    keymap_unref: load_sym!(c"xkb_keymap_unref", unsafe extern "C" fn(*mut c_void)),
                    keymap_min_keycode: load_sym!(
                        c"xkb_keymap_min_keycode",
                        unsafe extern "C" fn(*mut c_void) -> u32
                    ),
                    keymap_max_keycode: load_sym!(
                        c"xkb_keymap_max_keycode",
                        unsafe extern "C" fn(*mut c_void) -> u32
                    ),
                    keymap_num_levels_for_key: load_sym!(
                        c"xkb_keymap_num_levels_for_key",
                        unsafe extern "C" fn(*mut c_void, u32, u32) -> u32
                    ),
                    keymap_key_get_syms_by_level: load_sym!(
                        c"xkb_keymap_key_get_syms_by_level",
                        unsafe extern "C" fn(*mut c_void, u32, u32, u32, *mut *const u32) -> c_int
                    ),
                })
            }
        })
        .as_ref()
    }

    fn compile_keysyms(&self, xkb: &XkbLayout) -> Option<HashSet<u32>> {
        let layout_c = CString::new(xkb.layout.as_str()).ok()?;
        let variant_c = CString::new(xkb.variant.as_str()).ok()?;
        let options_c = CString::new(xkb.options.as_str()).ok()?;

        // SAFETY: Every pointer passed to libxkbcommon lives across the call,
        // and both context and keymap are unconditionally unreferenced before
        // returning.
        unsafe {
            let ctx = (self.context_new)(XKB_CONTEXT_NO_ENVIRONMENT_NAMES);
            if ctx.is_null() {
                return None;
            }
            (self.context_set_log_level)(ctx, XKB_LOG_LEVEL_CRITICAL);

            let names = XkbRuleNames {
                rules: std::ptr::null(),
                model: std::ptr::null(),
                layout: layout_c.as_ptr(),
                variant: variant_c.as_ptr(),
                options: options_c.as_ptr(),
            };
            let mut keymap = (self.keymap_new_from_names)(ctx, &names, 0);
            if keymap.is_null() && !xkb.options.is_empty() {
                let fallback_names = XkbRuleNames {
                    rules: std::ptr::null(),
                    model: std::ptr::null(),
                    layout: layout_c.as_ptr(),
                    variant: variant_c.as_ptr(),
                    options: c"".as_ptr(),
                };
                keymap = (self.keymap_new_from_names)(ctx, &fallback_names, 0);
            }
            if keymap.is_null() {
                (self.context_unref)(ctx);
                return None;
            }

            let min_kc = (self.keymap_min_keycode)(keymap);
            let max_kc = (self.keymap_max_keycode)(keymap);
            let mut keysyms = HashSet::new();
            for kc in min_kc..=max_kc {
                let levels = (self.keymap_num_levels_for_key)(keymap, kc, 0);
                for level in 0..levels {
                    let mut syms: *const u32 = std::ptr::null();
                    let count =
                        (self.keymap_key_get_syms_by_level)(keymap, kc, 0, level, &mut syms);
                    if count == 1 && !syms.is_null() {
                        keysyms.insert(*syms);
                    }
                }
            }

            (self.keymap_unref)(keymap);
            (self.context_unref)(ctx);
            (!keysyms.is_empty()).then_some(keysyms)
        }
    }
}

fn compile_xkb_keysyms(xkb: &XkbLayout) -> Option<Arc<HashSet<u32>>> {
    static CACHE: OnceLock<std::sync::Mutex<HashMap<XkbLayout, Arc<HashSet<u32>>>>> =
        OnceLock::new();
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(existing) = guard.get(xkb) {
            return Some(Arc::clone(existing));
        }
    }
    let lib = XkbCommonLib::load()?;
    let compiled = Arc::new(lib.compile_keysyms(xkb)?);
    if let Ok(mut guard) = cache.lock() {
        guard.insert(xkb.clone(), Arc::clone(&compiled));
    }
    Some(compiled)
}

async fn run_gsettings_get(key: &str) -> Option<String> {
    let output = tokio::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.input-sources", key])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output()
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

/// Query GNOME's active XKB layout via GSettings and compile its group-0
/// keysym set through `libxkbcommon`.
async fn detect_gnome_layout_status() -> GnomeLayoutStatus {
    let (mru_raw, options_raw) = tokio::join!(
        run_gsettings_get("mru-sources"),
        run_gsettings_get("xkb-options"),
    );

    let active_xkb =
        if let Some(pair) = select_active_gnome_xkb_source(mru_raw.as_deref(), None, None) {
            Some(pair)
        } else if mru_raw
            .as_deref()
            .is_some_and(|raw| !parse_gnome_input_sources(raw).is_empty())
        {
            // mru-sources is populated and its active source is non-XKB (e.g. IBus).
            None
        } else {
            let (sources_raw, current_raw) =
                tokio::join!(run_gsettings_get("sources"), run_gsettings_get("current"),);
            select_active_gnome_xkb_source(
                mru_raw.as_deref(),
                sources_raw.as_deref(),
                current_raw.as_deref(),
            )
        };

    let Some((layout, variant)) = active_xkb else {
        return GnomeLayoutStatus::Unknown;
    };
    let options = options_raw
        .as_deref()
        .map(parse_gnome_string_array)
        .unwrap_or_default()
        .join(",");
    let xkb = XkbLayout {
        layout,
        variant,
        options,
    };
    match compile_xkb_keysyms(&xkb) {
        Some(keysyms) => GnomeLayoutStatus::Verified {
            layout_label: xkb.display_name(),
            keysyms,
        },
        None => GnomeLayoutStatus::Unknown,
    }
}

/// On GNOME Wayland (mutter), `NotifyKeyboardKeysym` silently drops any keysym
/// missing from the active XKB group while still returning `Ok(())` (#1320).
/// Check every character we are about to send before injecting any keystrokes
/// so the output chain can cleanly fall back to the next driver.
fn validate_for_desktop(
    desktop: Option<&str>,
    text: &str,
    append_text: Option<&str>,
    resolve_layout: impl FnOnce() -> GnomeLayoutStatus,
) -> Result<(), OutputError> {
    if !is_gnome_desktop(desktop) {
        return Ok(());
    }

    let chars = text
        .chars()
        .chain(append_text.into_iter().flat_map(str::chars));

    match resolve_layout() {
        GnomeLayoutStatus::Verified {
            layout_label,
            keysyms,
        } => {
            let mut missing_count = 0usize;
            let mut first_cp = None;
            for ch in chars {
                let sym = emitted_keysym(ch) as u32;
                if !keysyms.contains(&sym) {
                    missing_count += 1;
                    first_cp.get_or_insert(ch as u32);
                }
            }
            if let Some(cp) = first_cp {
                return Err(OutputError::PortalFailed(format!(
                    "active GNOME keyboard layout '{}' cannot type {} character(s) \
                     (first: U+{:04X}); declining so the next output driver can deliver it",
                    layout_label, missing_count, cp
                )));
            }
            Ok(())
        }
        GnomeLayoutStatus::Unknown => {
            let mut missing_count = 0usize;
            let mut first_cp = None;
            for ch in chars {
                if !is_gnome_unverified_safe_ascii(ch) {
                    missing_count += 1;
                    first_cp.get_or_insert(ch as u32);
                }
            }
            if let Some(cp) = first_cp {
                return Err(OutputError::PortalFailed(format!(
                    "active GNOME keyboard layout could not be verified for {} \
                     non-ASCII/special character(s) (first: U+{:04X}); declining to avoid \
                     silently dropped keys",
                    missing_count, cp
                )));
            }
            Ok(())
        }
    }
}

/// Send one key state transition via NotifyKeyboardKeysym.
async fn notify(
    rd: &Proxy<'_>,
    session: &ObjectPath<'_>,
    keysym: i32,
    state: u32,
) -> Result<(), OutputError> {
    let options: HashMap<&str, Value> = HashMap::new();
    rd.call::<_, _, ()>("NotifyKeyboardKeysym", &(session, options, keysym, state))
        .await
        .map_err(|e| OutputError::PortalFailed(e.to_string()))
}

/// Press then release a single keysym.
async fn tap(rd: &Proxy<'_>, session: &ObjectPath<'_>, keysym: i32) -> Result<(), OutputError> {
    notify(rd, session, keysym, KEY_PRESSED).await?;
    notify(rd, session, keysym, KEY_RELEASED).await
}

/// Probe whether the RemoteDesktop portal is present and offers keyboard
/// input, WITHOUT creating a session (no consent dialog). Used by the driver's
/// availability check and by `voxtype setup` status.
pub async fn probe_available() -> bool {
    let Ok(conn) = Connection::session().await else {
        return false;
    };
    let Ok(rd) = Proxy::new(&conn, PORTAL_DEST, PORTAL_PATH, RD_IFACE).await else {
        return false;
    };
    matches!(
        rd.get_property::<u32>("AvailableDeviceTypes").await,
        Ok(types) if types & DEVICE_KEYBOARD != 0
    )
}

/// Portal-based text output holding one persistent RemoteDesktop session.
pub struct PortalOutput {
    auto_submit: bool,
    append_text: Option<String>,
    type_delay_ms: u32,
    pre_type_delay_ms: u32,
    shift_enter_newlines: bool,
    #[cfg(test)]
    desktop_override: Option<Option<String>>,
    #[cfg(test)]
    gnome_layout_override: Option<GnomeLayoutStatus>,
}

impl PortalOutput {
    pub fn new(
        auto_submit: bool,
        append_text: Option<String>,
        type_delay_ms: u32,
        pre_type_delay_ms: u32,
        shift_enter_newlines: bool,
    ) -> Self {
        Self {
            auto_submit,
            append_text,
            type_delay_ms,
            pre_type_delay_ms,
            shift_enter_newlines,
            #[cfg(test)]
            desktop_override: None,
            #[cfg(test)]
            gnome_layout_override: None,
        }
    }

    async fn type_str(
        &self,
        rd: &Proxy<'_>,
        session: &ObjectPath<'_>,
        text: &str,
    ) -> Result<(), OutputError> {
        for ch in text.chars() {
            let keysym = emitted_keysym(ch);
            tap(rd, session, keysym).await?;
            if self.type_delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(self.type_delay_ms as u64)).await;
            }
        }
        Ok(())
    }

    async fn shift_return(
        &self,
        rd: &Proxy<'_>,
        session: &ObjectPath<'_>,
    ) -> Result<(), OutputError> {
        notify(rd, session, KEYSYM_SHIFT_L, KEY_PRESSED).await?;
        tap(rd, session, KEYSYM_RETURN).await?;
        notify(rd, session, KEYSYM_SHIFT_L, KEY_RELEASED).await
    }

    /// Emit the full payload (text, optional appended text, optional Enter) on
    /// an already-open session.
    async fn emit(
        &self,
        rd: &Proxy<'_>,
        session: &ObjectPath<'_>,
        text: &str,
    ) -> Result<(), OutputError> {
        if self.shift_enter_newlines && text.contains('\n') {
            let segments: Vec<&str> = text.split('\n').collect();
            let last = segments.len() - 1;
            for (i, segment) in segments.iter().enumerate() {
                if !segment.is_empty() {
                    self.type_str(rd, session, segment).await?;
                }
                if i < last {
                    self.shift_return(rd, session).await?;
                }
            }
        } else {
            self.type_str(rd, session, text).await?;
        }

        if let Some(ref append) = self.append_text {
            self.type_str(rd, session, append).await?;
        }
        if self.auto_submit {
            tap(rd, session, KEYSYM_RETURN).await?;
        }
        Ok(())
    }

    /// Emit on the given session, building a RemoteDesktop proxy on its
    /// connection.
    async fn emit_on(&self, sess: &PortalSession, text: &str) -> Result<(), OutputError> {
        let rd = Proxy::new(&sess.conn, PORTAL_DEST, PORTAL_PATH, RD_IFACE)
            .await
            .map_err(|e| OutputError::PortalFailed(format!("remote desktop proxy: {e}")))?;
        self.emit(&rd, &sess.session.as_ref(), text).await
    }
}

#[async_trait::async_trait]
impl TextOutput for PortalOutput {
    async fn output(&self, text: &str) -> Result<(), OutputError> {
        if text.is_empty() {
            return Ok(());
        }

        // Check GNOME's active XKB layout before opening a portal session or
        // injecting any keystrokes so unsupported characters trigger a clean
        // fallback instead of partial text (#1320).
        let desktop = {
            #[cfg(test)]
            {
                match &self.desktop_override {
                    Some(overridden) => overridden.clone(),
                    None => std::env::var("XDG_CURRENT_DESKTOP").ok(),
                }
            }
            #[cfg(not(test))]
            {
                std::env::var("XDG_CURRENT_DESKTOP").ok()
            }
        };
        if is_gnome_desktop(desktop.as_deref()) {
            let status = {
                #[cfg(test)]
                {
                    match &self.gnome_layout_override {
                        Some(overridden) => overridden.clone(),
                        None => detect_gnome_layout_status().await,
                    }
                }
                #[cfg(not(test))]
                {
                    detect_gnome_layout_status().await
                }
            };
            validate_for_desktop(
                desktop.as_deref(),
                text,
                self.append_text.as_deref(),
                || status,
            )?;
        }

        if self.pre_type_delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(self.pre_type_delay_ms as u64)).await;
        }

        let mut guard = session_cell().lock().await;
        if guard.is_none() {
            *guard = Some(open_session().await?);
        }

        // First attempt on the warm session.
        let first = self.emit_on(guard.as_ref().unwrap(), text).await;
        if first.is_ok() {
            return Ok(());
        }

        // The portal may have closed the session out from under us (suspend,
        // revoke, portal restart). Drop it, reopen once, and retry.
        tracing::warn!(
            "portal: typing failed ({}); reopening session and retrying",
            first.unwrap_err()
        );
        *guard = None;
        let reopened = open_session().await?;
        let retry = self.emit_on(&reopened, text).await;
        *guard = Some(reopened);
        retry
    }

    async fn is_available(&self) -> bool {
        // A live session means it is available (and avoids a needless probe).
        if session_cell().lock().await.is_some() {
            return true;
        }
        probe_available().await
    }

    fn name(&self) -> &'static str {
        "portal"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keysym_ascii_maps_directly() {
        assert_eq!(keysym_for_char('A'), 0x41);
        assert_eq!(keysym_for_char(' '), 0x20);
        assert_eq!(keysym_for_char('~'), 0x7E);
    }

    #[test]
    fn keysym_latin1_maps_directly() {
        assert_eq!(keysym_for_char('\u{E9}'), 0xE9); // é
        assert_eq!(keysym_for_char('\u{FF}'), 0xFF); // ÿ
    }

    #[test]
    fn keysym_beyond_latin1_uses_unicode_convention() {
        assert_eq!(keysym_for_char('\u{4F60}'), 0x0100_0000 + 0x4F60); // 你
        assert_eq!(keysym_for_char('\u{1F389}'), 0x0100_0000 + 0x1F389); // 🎉
    }

    #[test]
    fn newline_falls_through_keysym_helper() {
        // keysym_for_char has no special case for '\n': 0x0A is below the
        // printable ranges, so it takes the Unicode-keysym branch. The typing
        // path never relies on this - type_str maps '\n' to Return first.
        assert_eq!(keysym_for_char('\n'), 0x0100_0000 + 0x0A);
    }

    #[test]
    fn name_is_portal() {
        let out = PortalOutput::new(false, None, 0, 0, false);
        assert_eq!(out.name(), "portal");
    }

    #[test]
    fn gnome_desktop_detection_handles_colon_lists_and_case() {
        assert!(is_gnome_desktop(Some("GNOME")));
        assert!(is_gnome_desktop(Some("ubuntu:GNOME")));
        assert!(is_gnome_desktop(Some("pop:gnome")));
        assert!(!is_gnome_desktop(Some("KDE")));
        assert!(!is_gnome_desktop(Some("Hyprland")));
        assert!(!is_gnome_desktop(Some("sway")));
        assert!(!is_gnome_desktop(None));
    }

    #[test]
    fn gvariant_input_source_parsing_and_selection() {
        assert_eq!(
            parse_gnome_input_sources("[('xkb', 'de+nodeadkeys'), ('xkb', 'us')]"),
            vec![
                ("xkb".to_string(), "de+nodeadkeys".to_string()),
                ("xkb".to_string(), "us".to_string()),
            ]
        );
        assert!(parse_gnome_input_sources("@a(ss) []").is_empty());
        assert_eq!(
            parse_gnome_string_array("['lv3:ralt_switch', 'eurosign:e']"),
            vec!["lv3:ralt_switch".to_string(), "eurosign:e".to_string()]
        );
        assert!(parse_gnome_string_array("@as []").is_empty());
        assert_eq!(parse_gnome_uint32("uint32 1\n"), Some(1));
        assert_eq!(parse_gnome_uint32("0"), Some(0));

        // mru-sources takes precedence over sources.
        assert_eq!(
            select_active_gnome_xkb_source(
                Some("[('xkb', 'de+nodeadkeys'), ('xkb', 'us')]"),
                Some("[('xkb', 'us'), ('xkb', 'de+nodeadkeys')]"),
                Some("uint32 0"),
            ),
            Some(("de".to_string(), "nodeadkeys".to_string()))
        );
        // Empty mru-sources falls back to sources[current].
        assert_eq!(
            select_active_gnome_xkb_source(
                Some("@a(ss) []"),
                Some("[('xkb', 'us'), ('xkb', 'us+altgr-intl')]"),
                Some("uint32 1"),
            ),
            Some(("us".to_string(), "altgr-intl".to_string()))
        );
        // Active IBus source returns None rather than falling back to XKB.
        assert_eq!(
            select_active_gnome_xkb_source(
                Some("[('ibus', 'mozc-jp'), ('xkb', 'us')]"),
                Some("[('xkb', 'us')]"),
                Some("uint32 0"),
            ),
            None
        );
    }

    fn verified_layout(layout: &str, variant: &str) -> GnomeLayoutStatus {
        let xkb = XkbLayout {
            layout: layout.to_string(),
            variant: variant.to_string(),
            options: String::new(),
        };
        let keysyms = compile_xkb_keysyms(&xkb)
            .expect("libxkbcommon.so.0 and standard xkb-data must compile standard layouts");
        GnomeLayoutStatus::Verified {
            layout_label: xkb.display_name(),
            keysyms,
        }
    }

    /// Issue #1320: GNOME with plain US layout must decline "Grüße" cleanly
    /// before sending any keystrokes instead of silently dropping ü and ß.
    #[test]
    fn gnome_us_layout_declines_german_text_and_allows_ascii() {
        let us = verified_layout("us", "");

        let err = validate_for_desktop(Some("ubuntu:GNOME"), "This is a Grüße.", None, || {
            us.clone()
        })
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("'us'"), "{msg}");
        assert!(msg.contains("2 character(s)"), "{msg}");
        assert!(msg.contains("U+00FC"), "{msg}");

        // Plain printable ASCII + newline succeeds on US layout.
        let all_ascii: String = (0x20u8..=0x7Eu8)
            .map(char::from)
            .chain(std::iter::once('\n'))
            .collect();
        validate_for_desktop(Some("GNOME"), &all_ascii, Some(" "), || us.clone())
            .expect("plain ASCII should succeed on GNOME US layout");
    }

    /// Issue #1320: "German (no dead keys)", standard German, and
    /// "English (intl., with AltGr dead keys)" all map ü and ß in group 0.
    #[test]
    fn gnome_german_and_altgr_intl_layouts_allow_german_text() {
        for (layout, variant) in [("de", "nodeadkeys"), ("de", ""), ("us", "altgr-intl")] {
            let status = verified_layout(layout, variant);
            validate_for_desktop(Some("GNOME"), "This is a Grüße.", None, || status.clone())
                .unwrap_or_else(|e| panic!("expected {layout}+{variant} to accept Grüße: {e}"));
        }

        // Characters absent even from German layout (e.g. Cyrillic / emoji) still decline cleanly.
        let de = verified_layout("de", "nodeadkeys");
        assert!(validate_for_desktop(Some("GNOME"), "Grüße 🎉", None, || de.clone()).is_err());
    }

    /// Non-Latin active GNOME layout (e.g. Russian) declines Latin ASCII text
    /// rather than letting mutter drop every Latin letter.
    #[test]
    fn gnome_russian_layout_declines_ascii_letters() {
        let ru = verified_layout("ru", "");
        let err = validate_for_desktop(Some("GNOME"), "Hello", None, || ru).unwrap_err();
        assert!(err.to_string().contains("'ru'"), "{err}");
    }

    /// When GNOME's active layout cannot be verified, ASCII stays allowed and
    /// non-ASCII declines cleanly before typing.
    #[test]
    fn gnome_unknown_layout_allows_ascii_and_declines_non_ascii() {
        validate_for_desktop(Some("GNOME"), "Hello, world!\n", Some(" "), || {
            GnomeLayoutStatus::Unknown
        })
        .expect("ASCII should be allowed when GNOME layout cannot be verified");

        let err = validate_for_desktop(Some("GNOME"), "This is a Grüße.", None, || {
            GnomeLayoutStatus::Unknown
        })
        .unwrap_err();
        assert!(err.to_string().contains("U+00FC"), "{err}");

        // Unsupported characters in append_text are caught before typing text too.
        assert!(
            validate_for_desktop(Some("GNOME"), "Hello", Some(" —"), || {
                GnomeLayoutStatus::Unknown
            })
            .is_err()
        );
    }

    /// Non-GNOME compositors (KDE Plasma, Hyprland, sway, etc.) skip the GNOME
    /// layout check completely so arbitrary Unicode stays layout-independent.
    #[test]
    fn non_gnome_compositors_skip_layout_check() {
        for desktop in [Some("KDE"), Some("Hyprland"), Some("sway"), None] {
            let mut called = false;
            validate_for_desktop(desktop, "Grüße 你好 🎉", None, || {
                called = true;
                GnomeLayoutStatus::Unknown
            })
            .unwrap_or_else(|e| panic!("desktop {desktop:?} should not reject Unicode: {e}"));
            assert!(
                !called,
                "layout resolver must not run on non-GNOME desktop {desktop:?}"
            );
        }
    }

    /// End-to-end fallback check for #1320: `PortalOutput` on GNOME with US
    /// layout declines "This is a Grüße." before opening a portal session, so
    /// the next driver in `driver_order` (clipboard) delivers the complete text.
    #[tokio::test]
    async fn gnome_portal_decline_falls_back_to_clipboard_with_full_text() {
        use std::sync::Mutex as StdMutex;

        struct MockPortal(PortalOutput);

        #[async_trait::async_trait]
        impl TextOutput for MockPortal {
            async fn output(&self, text: &str) -> Result<(), OutputError> {
                self.0.output(text).await
            }
            async fn is_available(&self) -> bool {
                true
            }
            fn name(&self) -> &'static str {
                self.0.name()
            }
        }

        struct MockClipboard(Arc<StdMutex<Vec<String>>>);

        #[async_trait::async_trait]
        impl TextOutput for MockClipboard {
            async fn output(&self, text: &str) -> Result<(), OutputError> {
                self.0.lock().unwrap().push(text.to_string());
                Ok(())
            }
            async fn is_available(&self) -> bool {
                true
            }
            fn name(&self) -> &'static str {
                "clipboard (wl-copy)"
            }
        }

        let mut portal = PortalOutput::new(false, None, 0, 0, false);
        portal.desktop_override = Some(Some("ubuntu:GNOME".to_string()));
        portal.gnome_layout_override = Some(verified_layout("us", ""));

        let copied = Arc::new(StdMutex::new(Vec::new()));
        let chain: Vec<Box<dyn TextOutput>> = vec![
            Box::new(MockPortal(portal)),
            Box::new(MockClipboard(Arc::clone(&copied))),
        ];

        let (report, res) =
            super::super::fallback::run_chain(&chain, "This is a Grüße.", false, None).await;

        let delivered = res.expect("clipboard fallback should deliver full text");
        assert_eq!(delivered.driver, "clipboard (wl-copy)");
        assert!(delivered.fell_back);
        assert_eq!(delivered.text, "This is a Grüße.");
        assert!(report.fell_back_to_clipboard());
        assert_eq!(copied.lock().unwrap().as_slice(), &["This is a Grüße."]);
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.skipped[0].name, "portal");
        match &report.skipped[0].reason {
            super::super::fallback::SkipReason::Failed(msg) => {
                assert!(msg.contains("U+00FC"), "{msg}");
            }
            other => panic!("expected Failed skip reason, got {other:?}"),
        }
    }
}
