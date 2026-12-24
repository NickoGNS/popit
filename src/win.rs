#![allow(unsafe_code)]

use crate::layout::{self, PhysicalPoint, PhysicalRect, PhysicalSize, PxPerLogical};
use crate::target::Target;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::mem::size_of;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, GetLastError, HANDLE, HWND, POINT,
    RECT, SIZE,
};
use windows::Win32::Graphics::Dwm::{
    DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_NCRENDERING_POLICY,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetMonitorInfoW, GetObjectW, HBITMAP, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    ReleaseDC,
};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Threading::{
    CreateEventW, INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, SetEvent, WaitForSingleObject,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, VK_LBUTTON, VK_SPACE,
};
use windows::Win32::UI::Shell::{
    ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETAUTOHIDEBAREX, APPBARDATA, ASSOCF_NONE,
    ASSOCSTR_EXECUTABLE, AssocQueryStringW, IShellItemImageFactory, SHAppBarMessage,
    SHCreateItemFromParsingName, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES,
    SHGetFileInfoW, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, DestroyIcon, GetClientRect, GetCursorPos, GetIconInfo,
    GetMessageW, GetWindowRect, HWND_TOPMOST, ICONINFO, MB_ICONERROR, MB_OK, MSG, MessageBoxW,
    SPI_GETCLIENTAREAANIMATION, SW_HIDE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetForegroundWindow, SetWindowPos, ShowWindow,
    SystemParametersInfoW, WM_HOTKEY,
};
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR, w};

pub const BACKGROUND_ARG: &str = "--background";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "Popit";

pub struct ToggleEvent(HANDLE);

// The handle is a kernel object; waiting on it from another thread is fine.
unsafe impl Send for ToggleEvent {}

impl ToggleEvent {
    pub fn wait(&self) {
        unsafe { WaitForSingleObject(self.0, INFINITE) };
    }
}

pub const AFTER_UPDATE_ARG: &str = "--after-update";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Shown,
    Hidden,
}

pub enum Claim {
    Owner(ToggleEvent),
    AlreadyRunning,
}

fn wait_for_exit(pid: u32) {
    unsafe {
        if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(process, 60_000);
            let _ = CloseHandle(process);
        }
    }
}

pub fn claim_instance(start: Start, after_update: Option<u32>) -> windows::core::Result<Claim> {
    if let Some(pid) = after_update {
        wait_for_exit(pid);
    }
    claim(&HSTRING::from("Local\\Popit.Toggle"), start)
}

fn claim(name: &HSTRING, start: Start) -> windows::core::Result<Claim> {
    unsafe {
        let event = CreateEventW(None, false, false, name)?;
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return Ok(Claim::Owner(ToggleEvent(event)));
        }
        let signalled = if start == Start::Shown {
            // This process got the taskbar click's foreground right; hand it on.
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            SetEvent(event)
        } else {
            Ok(())
        };
        let _ = CloseHandle(event);
        signalled.map(|()| Claim::AlreadyRunning)
    }
}

/// `%SystemRoot%\<rel>`: a program is run from here by full path, so a look-alike earlier on
/// PATH or beside our exe is never run instead.
pub fn system_file(rel: &str) -> Result<PathBuf, String> {
    let root = std::env::var_os("SystemRoot").ok_or("no %SystemRoot%")?;
    Ok(PathBuf::from(root).join(rel))
}

pub const RADIAL_KEY: u16 = VK_SPACE.0;

pub fn listen_radial_hotkey(on_press: impl Fn() + Send + 'static) -> Result<(), String> {
    let (registered, result) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        // Hotkey messages go to the registering thread's queue.
        let chord = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        let taken = RegisterHotKey(None, 1, chord, RADIAL_KEY as u32).map_err(|e| {
            format!("Radial selector off: Ctrl+Alt+Space is taken by another app ({e})")
        });
        let failed = taken.is_err();
        let _ = registered.send(taken);
        if failed {
            return;
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_HOTKEY {
                on_press();
            }
        }
    });
    result.recv().unwrap_or(Ok(()))
}

pub fn key_down(vkey: u16) -> bool {
    unsafe { GetAsyncKeyState(vkey as i32) < 0 }
}

pub fn left_button_down() -> bool {
    key_down(VK_LBUTTON.0)
}

pub fn hwnd(window: &impl HasWindowHandle) -> HWND {
    match window.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => HWND(h.hwnd.get() as _),
        #[cfg(test)]
        Err(_) => HWND::default(),
        _ => unreachable!("gpui windows are Win32 windows"),
    }
}

/// Windows 11 draws a 1px frame and rounds the corners of every top-level window, which shows as
/// a box around our own rounded, transparent content. Ignored on Windows 10, which has neither.
pub fn strip_frame(hwnd: HWND) {
    let set = |attr, value: u32| unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            attr,
            &value as *const u32 as _,
            size_of::<u32>() as u32,
        );
    };
    set(DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
    // The drop shadow is non-client rendering; turning it off leaves only our own pixels.
    set(DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED.0 as u32);
    set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0 as u32);
}

/// Windows' "Animation effects" switch (Settings > Accessibility > Visual effects). On if unreadable.
pub fn animations_enabled() -> bool {
    let mut on = BOOL(1);
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut on as *mut BOOL as _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_err() || on.as_bool()
}

pub fn cursor_pos() -> PhysicalPoint {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    PhysicalPoint { x: p.x, y: p.y }
}

pub struct Monitor {
    pub bounds: PhysicalRect,
    pub work: PhysicalRect,
    pub px_per_logical: PxPerLogical,
}

pub fn monitor_at(p: PhysicalPoint) -> Monitor {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x: p.x, y: p.y }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(hmon, &mut info);
        let (mut dpi, mut _dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi, &mut _dpi_y);
        let bounds = rect(info.rcMonitor);
        let mut work = rect(info.rcWork);
        if work == bounds
            && let Some(bar) = auto_hide_bar(bounds)
        {
            work = layout::work_without_bar(bounds, bar);
        }
        Monitor {
            bounds,
            work,
            px_per_logical: PxPerLogical(dpi as f32 / 96.0),
        }
    }
}

/// The part of this monitor an auto-hide taskbar covers right now (all of it just after a click).
fn auto_hide_bar(mon: PhysicalRect) -> Option<PhysicalRect> {
    [ABE_BOTTOM, ABE_TOP, ABE_LEFT, ABE_RIGHT]
        .into_iter()
        .find_map(|edge| unsafe {
            let mut data = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                uEdge: edge,
                rc: RECT {
                    left: mon.left,
                    top: mon.top,
                    right: mon.right,
                    bottom: mon.bottom,
                },
                ..Default::default()
            };
            let bar = HWND(SHAppBarMessage(ABM_GETAUTOHIDEBAREX, &mut data) as _);
            if bar.is_invalid() {
                return None;
            }
            let mut r = RECT::default();
            GetWindowRect(bar, &mut r).ok()?;
            let clip = PhysicalRect {
                left: r.left.max(mon.left),
                top: r.top.max(mon.top),
                right: r.right.min(mon.right),
                bottom: r.bottom.min(mon.bottom),
            };
            (clip.left < clip.right && clip.top < clip.bottom).then_some(clip)
        })
}

fn rect(r: RECT) -> PhysicalRect {
    PhysicalRect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

#[cfg(test)]
thread_local!(pub static SHOWN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

/// Must not run inside a gpui update: the resize it causes re-enters gpui.
pub fn show_at(hwnd: HWND, origin: PhysicalPoint, size: PhysicalSize) {
    #[cfg(test)]
    SHOWN.with(|n| n.set(n.get() + 1));
    unsafe {
        // A second pass undoes the size Windows suggests when the move crosses a DPI change.
        for _ in 0..2 {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                origin.x,
                origin.y,
                size.w,
                size.h,
                SWP_SHOWWINDOW,
            );
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r).is_ok()
                && (r.left, r.top, r.right - r.left, r.bottom - r.top)
                    == (origin.x, origin.y, size.w, size.h)
            {
                break;
            }
        }
        // gpui insets the client area by the frame thickness (left, right, bottom) and a pixel at
        // the top. Grow the window by that so the client is the size we asked for.
        let (mut r, mut c) = (RECT::default(), RECT::default());
        if GetWindowRect(hwnd, &mut r).is_ok() && GetClientRect(hwnd, &mut c).is_ok() {
            let dx = (r.right - r.left) - c.right;
            let dy = (r.bottom - r.top) - c.bottom;
            if dx > 0 || dy > 0 {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    origin.x - dx / 2,
                    origin.y - (dy - dx / 2),
                    size.w + dx,
                    size.h + dy,
                    SWP_NOACTIVATE,
                );
            }
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

pub fn hide(hwnd: HWND) {
    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
}

/// Balanced COM init. RPC_E_CHANGED_MODE means the thread already has COM: use it, don't uninit.
struct Com(bool);

impl Com {
    fn init() -> Self {
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

pub struct Bgra {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

pub fn load_icon(target: &Target, px: i32) -> Option<Bgra> {
    let _com = Com::init();
    // A URL's own shell item has a blank page icon: show the app that opens its scheme.
    let handler = match target {
        Target::Url(url) => url
            .split_once("://")
            .and_then(|(scheme, _)| scheme_handler(scheme)),
        _ => None,
    };
    let source = handler.map_or_else(|| HSTRING::from(target.as_str()), HSTRING::from);
    unsafe {
        let item: windows::core::Result<IShellItemImageFactory> =
            SHCreateItemFromParsingName(&source, None);
        if let Ok(bitmap) = item.and_then(|f| {
            f.GetImage(
                SIZE { cx: px, cy: px },
                SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
            )
        }) {
            let image = bitmap_bgra(bitmap);
            let _ = DeleteObject(bitmap.into());
            if let Some(mut image) = image {
                // The shell hands out premultiplied pixels; gpui draws straight alpha.
                for p in image.data.as_chunks_mut::<4>().0 {
                    let a = p[3] as u32;
                    if a > 0 && a < 255 {
                        for c in &mut p[..3] {
                            *c = (*c as u32 * 255 / a).min(255) as u8;
                        }
                    }
                }
                return Some(image);
            }
        }
    }
    file_type_icon(&source)
}

fn file_type_icon(source: &HSTRING) -> Option<Bgra> {
    unsafe {
        let mut info = SHFILEINFOW::default();
        let found = SHGetFileInfoW(
            source,
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
        );
        if found == 0 || info.hIcon.is_invalid() {
            return None;
        }
        let mut icon = ICONINFO::default();
        let image = GetIconInfo(info.hIcon, &mut icon).ok().and_then(|()| {
            let image = bitmap_bgra(icon.hbmColor);
            let _ = DeleteObject(icon.hbmColor.into());
            let _ = DeleteObject(icon.hbmMask.into());
            image
        });
        let _ = DestroyIcon(info.hIcon);
        image
    }
}

fn scheme_handler(scheme: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            &HSTRING::from(scheme),
            w!("open"),
            Some(PWSTR(buf.as_mut_ptr())),
            &mut len,
        )
    }
    .ok()
    .ok()?;
    // `len` counts the trailing NUL.
    Some(String::from_utf16_lossy(
        &buf[..len.saturating_sub(1) as usize],
    ))
}

unsafe fn bitmap_bgra(bitmap: HBITMAP) -> Option<Bgra> {
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(
            bitmap.into(),
            size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut BITMAP as _),
        ) == 0
        {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let lines = GetDIBits(
            dc,
            bitmap,
            0,
            h as u32,
            Some(data.as_mut_ptr().cast()),
            &mut bi,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        if lines == 0 {
            return None;
        }
        // Old icons carry no alpha channel at all.
        if data.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
            data.as_chunks_mut::<4>()
                .0
                .iter_mut()
                .for_each(|p| p[3] = 255);
        }
        Some(Bgra {
            width: w as u32,
            height: h as u32,
            data,
        })
    }
}

pub fn launch(target: &Target, args: Option<&str>) -> Result<(), String> {
    let _com = Com::init();
    let target = target.as_str();
    let file = HSTRING::from(target);
    let args = args.map(HSTRING::from);
    let dir = Path::new(target)
        .parent()
        .filter(|d| d.is_dir())
        .map(|d| HSTRING::from(d.as_os_str()));
    let ptr = |s: &Option<HSTRING>| s.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
    let code = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &file,
            ptr(&args),
            ptr(&dir),
            SW_SHOWNORMAL,
        )
    }
    .0 as isize;
    // ShellExecuteW reports failure as a value of 32 or less.
    if code > 32 {
        Ok(())
    } else {
        Err(format!("Could not open {target} (error {code})"))
    }
}

pub use entry_menu::{MenuOutcome, ShellMenu, reveal, shortcut_target};

mod entry_menu {
    use super::{Com, PhysicalPoint, system_file};
    use crate::target::Target;
    use std::cell::RefCell;
    use std::mem::size_of;
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::sync::mpsc::Sender;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ,
    };
    use windows::Win32::UI::Shell::{
        BHID_SFUIObject, CMF_NORMAL, CMINVOKECOMMANDINFO, DefSubclassProc, IContextMenu,
        IContextMenu2, IShellItem, IShellLinkW, SHCreateItemFromParsingName, SetWindowSubclass,
        ShellLink,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreatePopupMenu, CreateWindowExW, DestroyMenu, DestroyWindow, DispatchMessageW, HMENU, MSG,
        PM_REMOVE, PeekMessageW, SW_SHOWNORMAL, SetForegroundWindow, TPM_RETURNCMD,
        TPM_RIGHTBUTTON, TrackPopupMenuEx, TranslateMessage, WINDOW_EX_STYLE, WM_DRAWITEM,
        WM_INITMENUPOPUP, WM_MEASUREITEM, WS_POPUP,
    };
    use windows::core::{HSTRING, Interface, PCSTR, w};

    pub fn reveal(target: &Target) -> Result<(), String> {
        let Target::Path(target) = target else {
            return Err("This entry is not a file, so it has no location".into());
        };
        let mut path = PathBuf::from(target);
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
            && let Some(resolved) = shortcut_target(target).filter(|p| p.exists())
        {
            path = resolved;
        }
        if !path.exists() {
            return Err(format!("{} no longer exists", path.display()));
        }
        std::process::Command::new(system_file("explorer.exe")?)
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .spawn()
            .map(drop)
            .map_err(|e| format!("Could not open Explorer ({e})"))
    }

    pub fn shortcut_target(lnk: &str) -> Option<PathBuf> {
        let _com = Com::init();
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            link.cast::<IPersistFile>()
                .ok()?
                .Load(&HSTRING::from(lnk), STGM_READ)
                .ok()?;
            let mut buf = [0u16; 260];
            link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            (len > 0).then(|| String::from_utf16_lossy(&buf[..len]).into())
        }
    }

    thread_local! {
        /// The open menu's owner-draw handler: submenus such as "Send to" fill in through it.
        static MENU2: RefCell<Option<IContextMenu2>> = const { RefCell::new(None) };
    }

    unsafe extern "system" fn host_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        if matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM)
            && let Some(cm) = MENU2.with(|m| m.borrow().clone())
            && unsafe { cm.HandleMenuMsg(msg, wparam, lparam) }.is_ok()
        {
            return LRESULT(i32::from(msg != WM_INITMENUPOPUP) as isize);
        }
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    pub enum MenuOutcome {
        Picked,
        Dismissed,
    }

    type Done = Box<dyn FnOnce(Result<MenuOutcome, String>) + Send>;

    enum Request {
        Show(PhysicalPoint, Done),
        Cancel,
    }

    pub struct ShellMenu(Sender<Request>);

    impl ShellMenu {
        pub fn prepare(target: &Target) -> Self {
            let (tx, rx) = std::sync::mpsc::channel::<Request>();
            let target = target.clone();
            std::thread::spawn(move || {
                let _com = Com::init();
                let built = Built::new(&target);
                match rx.recv() {
                    Ok(Request::Show(at, done)) => match built {
                        Ok(b) => {
                            let shown = b.show(at);
                            let picked = matches!(shown, Ok(MenuOutcome::Picked));
                            done(shown);
                            if picked {
                                b.linger();
                            }
                        }
                        Err(e) => done(Err(e)),
                    },
                    Ok(Request::Cancel) | Err(_) => {}
                }
            });
            Self(tx)
        }

        pub fn show(
            &self,
            at: PhysicalPoint,
            done: impl FnOnce(Result<MenuOutcome, String>) + Send + 'static,
        ) {
            let _ = self.0.send(Request::Show(at, Box::new(done)));
        }
    }

    impl Drop for ShellMenu {
        fn drop(&mut self) {
            let _ = self.0.send(Request::Cancel);
        }
    }

    struct Built {
        cm: IContextMenu,
        menu: HMENU,
        host: HWND,
    }

    impl Built {
        fn new(target: &Target) -> Result<Self, String> {
            let err = |e: windows::core::Error| e.message();
            unsafe {
                let item: IShellItem =
                    SHCreateItemFromParsingName(&HSTRING::from(target.as_str()), None)
                        .map_err(|_| "Windows has no menu for this entry".to_string())?;
                let cm: IContextMenu = item.BindToHandler(None, &BHID_SFUIObject).map_err(err)?;
                // A hidden window owns the menu: it must be foreground for a click elsewhere to close it.
                let host = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    w!(""),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    None,
                    None,
                )
                .map_err(err)?;
                let menu = CreatePopupMenu().map_err(err)?;
                let built = Self { cm, menu, host };
                built
                    .cm
                    .QueryContextMenu(menu, 0, 1, 0x7fff, CMF_NORMAL)
                    .ok()
                    .map_err(err)?;
                MENU2.with(|m| *m.borrow_mut() = built.cm.cast::<IContextMenu2>().ok());
                let _ = SetWindowSubclass(host, Some(host_proc), 1, 0);
                Ok(built)
            }
        }

        /// A picked verb may go on after `InvokeCommand` returns (Properties and Send to open
        /// their window a moment later, owned by our window).
        fn linger(&self) {
            let end = Instant::now() + Duration::from_secs(5);
            let mut msg = MSG::default();
            while Instant::now() < end {
                unsafe {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        fn show(&self, at: PhysicalPoint) -> Result<MenuOutcome, String> {
            unsafe {
                let _ = SetForegroundWindow(self.host);
                let pick = TrackPopupMenuEx(
                    self.menu,
                    (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
                    at.x,
                    at.y,
                    self.host,
                    None,
                )
                .0;
                if pick <= 0 {
                    return Ok(MenuOutcome::Dismissed);
                }
                let info = CMINVOKECOMMANDINFO {
                    cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                    hwnd: self.host,
                    lpVerb: PCSTR((pick - 1) as usize as *const u8),
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                };
                self.cm
                    .InvokeCommand(&info)
                    .map(|()| MenuOutcome::Picked)
                    .map_err(|e| e.message())
            }
        }
    }

    impl Drop for Built {
        fn drop(&mut self) {
            MENU2.with(|m| *m.borrow_mut() = None);
            unsafe {
                let _ = DestroyMenu(self.menu);
                let _ = DestroyWindow(self.host);
            }
        }
    }
}

pub fn show_error(text: &str) {
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("Popit"),
            MB_OK | MB_ICONERROR,
        );
    }
}

pub fn focus(hwnd: HWND) {
    let _ = unsafe { SetForegroundWindow(hwnd) };
}

fn run_command(exe: &Path) -> String {
    format!("\"{}\" {BACKGROUND_ARG}", exe.display())
}

pub fn set_launch_at_login(on: bool) -> Result<(), String> {
    set_run_value(RUN_KEY, on)
}

fn set_run_value(path: &str, on: bool) -> Result<(), String> {
    let key = windows_registry::CURRENT_USER
        .create(path)
        .map_err(|e| e.message())?;
    let result = if on {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        key.set_string(RUN_VALUE, run_command(&exe))
    } else {
        match key.remove_value(RUN_VALUE) {
            Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(()),
            r => r,
        }
    };
    result.map_err(|e| e.message())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::WAIT_OBJECT_0;

    #[test]
    fn the_login_entry_quotes_a_path_with_spaces() {
        assert_eq!(
            run_command(Path::new(r"C:\Program Files\Popit\popit.exe")),
            r#""C:\Program Files\Popit\popit.exe" --background"#
        );
    }

    struct ScratchKey(String);

    impl ScratchKey {
        fn new(name: &str) -> Self {
            Self(format!(
                r"Software\Popit.Test.{name}.{}",
                std::process::id()
            ))
        }
    }

    impl Drop for ScratchKey {
        fn drop(&mut self) {
            let _ = windows_registry::CURRENT_USER.remove_tree(&self.0);
        }
    }

    #[test]
    fn a_login_entry_can_be_removed_whether_or_not_it_is_there() {
        let scratch = ScratchKey::new("login");
        let path = &scratch.0;
        assert_eq!(set_run_value(path, false), Ok(()), "nothing to remove");
        assert_eq!(set_run_value(path, true), Ok(()));
        let key = windows_registry::CURRENT_USER.open(path).unwrap();
        let exe = std::env::current_exe().unwrap();
        assert_eq!(key.get_string(RUN_VALUE).unwrap(), run_command(&exe));
        assert_eq!(set_run_value(path, false), Ok(()));
        assert!(key.get_string(RUN_VALUE).is_err(), "the entry is gone");
    }

    #[test]
    fn a_second_start_pokes_the_owner_unless_it_is_a_background_start() {
        let name = HSTRING::from(format!("Local\\Popit.Test.{}", std::process::id()));
        let Ok(Claim::Owner(owner)) = claim(&name, Start::Shown) else {
            panic!("the first start owns the event");
        };
        let signalled = |wait_ms| unsafe { WaitForSingleObject(owner.0, wait_ms) } == WAIT_OBJECT_0;
        assert!(matches!(
            claim(&name, Start::Hidden),
            Ok(Claim::AlreadyRunning)
        ));
        assert!(!signalled(0), "a background start leaves the owner alone");
        assert!(matches!(
            claim(&name, Start::Shown),
            Ok(Claim::AlreadyRunning)
        ));
        assert!(signalled(0), "a plain start tells it to toggle");
    }

    #[test]
    fn system_files_come_from_the_windows_folder() {
        let explorer = system_file("explorer.exe").unwrap();
        assert!(explorer.is_absolute() && explorer.exists());
    }

    #[test]
    fn a_taken_chord_is_reported() {
        let _first = listen_radial_hotkey(|| {});
        let second = listen_radial_hotkey(|| {});
        assert!(second.unwrap_err().contains("Ctrl+Alt+Space"));
    }
}
