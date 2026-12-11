//! Taskbar button extras: track progress as a bar on the button, and
//! previous / play-pause / next buttons in its thumbnail preview.
//!
//! Windows: `ITaskbarList3` (bar: normal = playing, yellow = paused; thumbnail
//! toolbar). The COM interface is called directly through its vtable so no big
//! dependency is needed. Other systems: does nothing.

/// What the bar should show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    Hidden,
    /// Fraction 0..=1 of the track, playing.
    Playing(f64),
    /// Fraction 0..=1 of the track, paused.
    Paused(f64),
}

impl Progress {
    pub fn from_track(position: f64, duration: f64, playing: bool) -> Self {
        // Unknown length (still loading, live stream): no bar.
        if !(duration.is_finite() && duration > 0.0 && position.is_finite()) {
            return Progress::Hidden;
        }
        let f = (position / duration).clamp(0.0, 1.0);
        if playing {
            Progress::Playing(f)
        } else {
            Progress::Paused(f)
        }
    }

    /// Rounded to the bar's resolution so equal values are not sent again.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    fn quantized(self) -> (u32, u64) {
        match self {
            Progress::Hidden => (TBPF_NOPROGRESS, 0),
            Progress::Playing(f) => (TBPF_NORMAL, (f * STEPS as f64).round() as u64),
            Progress::Paused(f) => (TBPF_PAUSED, (f * STEPS as f64).round() as u64),
        }
    }
}

/// A button in the taskbar thumbnail preview was clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbButton {
    Previous,
    PlayPause,
    Next,
}

const STEPS: u64 = 10_000;
const TBPF_NOPROGRESS: u32 = 0;
const TBPF_NORMAL: u32 = 2;
const TBPF_PAUSED: u32 = 8;

/// Symbols of the thumbnail buttons.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
enum Glyph {
    Previous,
    Play,
    Pause,
    Next,
}

type Point = (f32, f32);

/// The symbol as convex polygons on a 16×16 grid.
fn shapes(g: Glyph) -> &'static [&'static [Point]] {
    const BAR_L: &[Point] = &[(3.0, 3.0), (5.0, 3.0), (5.0, 13.0), (3.0, 13.0)];
    const BAR_R: &[Point] = &[(11.0, 3.0), (13.0, 3.0), (13.0, 13.0), (11.0, 13.0)];
    match g {
        Glyph::Play => &[&[(4.5, 2.5), (13.5, 8.0), (4.5, 13.5)]],
        Glyph::Pause => &[
            &[(4.0, 3.0), (6.5, 3.0), (6.5, 13.0), (4.0, 13.0)],
            &[(9.5, 3.0), (12.0, 3.0), (12.0, 13.0), (9.5, 13.0)],
        ],
        Glyph::Next => &[&[(3.0, 3.0), (10.5, 8.0), (3.0, 13.0)], BAR_R],
        Glyph::Previous => &[&[(13.0, 3.0), (13.0, 13.0), (5.5, 8.0)], BAR_L],
    }
}

fn inside(poly: &[Point], (px, py): Point) -> bool {
    let mut sign = 0.0f32;
    for (i, &(ax, ay)) in poly.iter().enumerate() {
        let (bx, by) = poly[(i + 1) % poly.len()];
        let c = (bx - ax) * (py - ay) - (by - ay) * (px - ax);
        if c != 0.0 {
            if sign == 0.0 {
                sign = c.signum();
            } else if c.signum() != sign {
                return false;
            }
        }
    }
    true
}

/// The symbol in one color as `size`×`size` alpha coverage (4×4 supersampling).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn glyph_alpha(g: Glyph, size: u32) -> Vec<u8> {
    const SS: u32 = 4;
    let unit = 16.0 / (size * SS) as f32;
    let polys = shapes(g);
    let mut out = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut hits = 0;
            for sy in 0..SS {
                for sx in 0..SS {
                    let p = (((x * SS + sx) as f32 + 0.5) * unit, ((y * SS + sy) as f32 + 0.5) * unit);
                    if polys.iter().any(|poly| inside(poly, p)) {
                        hits += 1;
                    }
                }
            }
            out.push((hits * 255 / (SS * SS)) as u8);
        }
    }
    out
}

#[cfg(target_os = "windows")]
pub use win::Taskbar;

#[cfg(not(target_os = "windows"))]
pub struct Taskbar;

#[cfg(not(target_os = "windows"))]
impl Taskbar {
    pub fn new(_window: &tao::window::Window, _on_click: impl Fn(ThumbButton) + 'static) -> Option<Self> {
        None
    }
    pub fn set_progress(&self, _p: Progress) {}
    pub fn set_playing(&self, _playing: bool) {}
}

#[cfg(target_os = "windows")]
mod win {
    use super::{glyph_alpha, Glyph, Progress, ThumbButton, STEPS, TBPF_NOPROGRESS};
    use std::{cell::Cell, ffi::c_void};
    use tao::{platform::windows::WindowExtWindows, window::Window};

    type Hresult = i32;
    type Hwnd = *mut c_void;
    type Handle = *mut c_void;
    type SubclassProc = unsafe extern "system" fn(Hwnd, u32, usize, isize, usize, usize) -> isize;

    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);

    const CLSID_TASKBAR_LIST: Guid = Guid(
        0x56FD_F344,
        0xFD6D,
        0x11D0,
        [0x95, 0x8A, 0x00, 0x60, 0x97, 0xC9, 0xA0, 0x90],
    );
    const IID_ITASKBAR_LIST3: Guid = Guid(
        0xEA1A_FB91,
        0x9E28,
        0x4B86,
        [0x90, 0xE9, 0x9E, 0x9F, 0x8A, 0x5E, 0xEF, 0xAF],
    );
    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const CLSCTX_INPROC_SERVER: u32 = 0x1;
    const WM_SETTINGCHANGE: u32 = 0x001A;
    const WM_COMMAND: u32 = 0x0111;
    const WM_NCDESTROY: u32 = 0x0082;
    const THBN_CLICKED: usize = 0x1800;
    const THB_ICON: u32 = 0x2;
    const THB_TOOLTIP: u32 = 0x4;
    const THB_FLAGS: u32 = 0x8;
    const SM_CXSMICON: i32 = 49;
    const SUBCLASS_ID: usize = 0x5954_4D44; // "YTMW"

    /// Thumbnail button ids (in the order shown).
    const ID_PREVIOUS: u32 = 1;
    const ID_PLAY_PAUSE: u32 = 2;
    const ID_NEXT: u32 = 3;

    /// vtable of ITaskbarList3 up to ThumbBarUpdateButtons (IUnknown, ITaskbarList, ITaskbarList2).
    #[repr(C)]
    struct Vtbl {
        _query_interface: usize,
        _add_ref: usize,
        release: unsafe extern "system" fn(*mut Com) -> u32,
        hr_init: unsafe extern "system" fn(*mut Com) -> Hresult,
        _add_tab: usize,
        _delete_tab: usize,
        _activate_tab: usize,
        _set_active_alt: usize,
        _mark_fullscreen_window: usize,
        set_progress_value: unsafe extern "system" fn(*mut Com, Hwnd, u64, u64) -> Hresult,
        set_progress_state: unsafe extern "system" fn(*mut Com, Hwnd, u32) -> Hresult,
        _register_tab: usize,
        _unregister_tab: usize,
        _set_tab_order: usize,
        _set_tab_active: usize,
        thumb_bar_add_buttons: unsafe extern "system" fn(*mut Com, Hwnd, u32, *const RawThumb) -> Hresult,
        thumb_bar_update_buttons: unsafe extern "system" fn(*mut Com, Hwnd, u32, *const RawThumb) -> Hresult,
    }

    #[repr(C)]
    struct Com {
        vtbl: *const Vtbl,
    }

    /// THUMBBUTTON
    #[repr(C)]
    struct RawThumb {
        mask: u32,
        id: u32,
        bitmap: u32,
        icon: Handle,
        tip: [u16; 260],
        flags: u32,
    }

    /// BITMAPINFOHEADER
    #[repr(C)]
    struct BitmapInfoHeader {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        x_ppm: i32,
        y_ppm: i32,
        clr_used: u32,
        clr_important: u32,
    }

    /// ICONINFO
    #[repr(C)]
    struct IconInfo {
        is_icon: i32,
        x_hotspot: u32,
        y_hotspot: u32,
        mask: Handle,
        color: Handle,
    }

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> Hresult;
        fn CoCreateInstance(
            clsid: *const Guid,
            outer: *mut c_void,
            ctx: u32,
            iid: *const Guid,
            out: *mut *mut c_void,
        ) -> Hresult;
    }
    #[link(name = "user32")]
    extern "system" {
        fn RegisterWindowMessageW(name: *const u16) -> u32;
        fn GetSystemMetrics(index: i32) -> i32;
        fn CreateIconIndirect(info: *const IconInfo) -> Handle;
        fn DestroyIcon(icon: Handle) -> i32;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn CreateDIBSection(
            hdc: Handle,
            info: *const BitmapInfoHeader,
            usage: u32,
            bits: *mut *mut c_void,
            section: Handle,
            offset: u32,
        ) -> Handle;
        fn CreateBitmap(width: i32, height: i32, planes: u32, bit_count: u32, bits: *const c_void) -> Handle;
        fn DeleteObject(obj: Handle) -> i32;
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            key: isize,
            subkey: *const u16,
            value: *const u16,
            flags: u32,
            kind: *mut u32,
            data: *mut c_void,
            len: *mut u32,
        ) -> i32;
    }
    #[link(name = "comctl32")]
    extern "system" {
        fn SetWindowSubclass(hwnd: Hwnd, proc_: SubclassProc, id: usize, data: usize) -> i32;
        fn RemoveWindowSubclass(hwnd: Hwnd, proc_: SubclassProc, id: usize) -> i32;
        fn DefSubclassProc(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// Whether the taskbar (and with it the thumbnail preview) is light.
    fn taskbar_is_light() -> bool {
        const HKEY_CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
        const RRF_RT_REG_DWORD: u32 = 0x10;
        let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let value = wide("SystemUsesLightTheme");
        let (mut data, mut len) = (0u32, 4u32);
        // SAFETY: buffers are valid for the given lengths.
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                &mut data as *mut u32 as *mut c_void,
                &mut len,
            )
        };
        rc == 0 && data != 0
    }

    /// A 32-bit icon with alpha from the symbol; null on failure.
    fn create_icon(g: Glyph, size: u32, rgb: [u8; 3]) -> Handle {
        let alpha = glyph_alpha(g, size);
        let header = BitmapInfoHeader {
            size: std::mem::size_of::<BitmapInfoHeader>() as u32,
            width: size as i32,
            height: -(size as i32), // top-down
            planes: 1,
            bit_count: 32,
            compression: 0, // BI_RGB
            size_image: 0,
            x_ppm: 0,
            y_ppm: 0,
            clr_used: 0,
            clr_important: 0,
        };
        // SAFETY: the DIB has size×size BGRA pixels; all handles are freed below.
        unsafe {
            let mut bits: *mut c_void = std::ptr::null_mut();
            let color = CreateDIBSection(std::ptr::null_mut(), &header, 0, &mut bits, std::ptr::null_mut(), 0);
            if color.is_null() || bits.is_null() {
                return std::ptr::null_mut();
            }
            let px = std::slice::from_raw_parts_mut(bits as *mut u8, alpha.len() * 4);
            for (i, a) in alpha.iter().enumerate() {
                px[i * 4..i * 4 + 4].copy_from_slice(&[rgb[2], rgb[1], rgb[0], *a]);
            }
            // The AND mask is ignored for 32-bit icons with alpha, but must exist.
            let mask_bits = vec![0u8; (size.div_ceil(16) * 2 * size) as usize];
            let mask = CreateBitmap(size as i32, size as i32, 1, 1, mask_bits.as_ptr() as *const c_void);
            let info = IconInfo {
                is_icon: 1,
                x_hotspot: 0,
                y_hotspot: 0,
                mask,
                color,
            };
            let icon = CreateIconIndirect(&info);
            DeleteObject(color);
            DeleteObject(mask);
            icon
        }
    }

    /// Icons for Previous, Play, Pause, Next in the current taskbar theme.
    fn create_icons() -> [Handle; 4] {
        // SAFETY: plain query.
        let size = (unsafe { GetSystemMetrics(SM_CXSMICON) }).max(16) as u32;
        let rgb = if taskbar_is_light() {
            [0x1F, 0x1F, 0x1F]
        } else {
            [0xFF, 0xFF, 0xFF]
        };
        [Glyph::Previous, Glyph::Play, Glyph::Pause, Glyph::Next].map(|g| create_icon(g, size, rgb))
    }

    fn destroy_icons(icons: [Handle; 4]) {
        for icon in icons.into_iter().filter(|i| !i.is_null()) {
            // SAFETY: created by `create_icon`, no longer referenced.
            unsafe { DestroyIcon(icon) };
        }
    }

    fn thumb(id: u32, icon: Handle, tip: &str) -> RawThumb {
        let mut t = RawThumb {
            mask: THB_ICON | THB_TOOLTIP | THB_FLAGS,
            id,
            bitmap: 0,
            icon,
            tip: [0; 260],
            flags: 0,
        };
        for (dst, src) in t.tip.iter_mut().zip(tip.encode_utf16().take(259)) {
            *dst = src;
        }
        t
    }

    /// Only used through shared references: the window hook can run re-entrantly
    /// during a COM call.
    struct Inner {
        list: *mut Com,
        hwnd: Hwnd,
        /// "TaskbarButtonCreated": arrives whenever the button is (re)created, e.g. after
        /// showing the window again from the tray or an Explorer restart. Bar and
        /// thumbnail buttons belong to the button and have to be set again then.
        button_created: u32,
        progress: Cell<(u32, u64)>,
        playing: Cell<bool>,
        /// The thumbnail toolbar can only be added once per button, then only updated.
        thumbs_added: Cell<bool>,
        /// Previous, Play, Pause, Next.
        icons: Cell<[Handle; 4]>,
        on_click: Box<dyn Fn(ThumbButton)>,
    }

    impl Inner {
        fn vt(&self) -> &Vtbl {
            // SAFETY: `list` is a valid ITaskbarList3 for as long as `Inner` lives.
            unsafe { &*(*self.list).vtbl }
        }

        fn apply_progress(&self) {
            let (state, value) = self.progress.get();
            // SAFETY: see `vt`.
            unsafe {
                if state != TBPF_NOPROGRESS {
                    (self.vt().set_progress_value)(self.list, self.hwnd, value, STEPS);
                }
                (self.vt().set_progress_state)(self.list, self.hwnd, state);
            }
        }

        fn sync_thumbs(&self) {
            let [prev, play, pause, next] = self.icons.get();
            let (icon, tip) = if self.playing.get() {
                (pause, "Pause")
            } else {
                (play, "Play")
            };
            let buttons = [
                thumb(ID_PREVIOUS, prev, "Previous track"),
                thumb(ID_PLAY_PAUSE, icon, tip),
                thumb(ID_NEXT, next, "Next track"),
            ];
            let n = buttons.len() as u32;
            // SAFETY: see `vt`; the taskbar copies the button data.
            unsafe {
                if !self.thumbs_added.get()
                    && (self.vt().thumb_bar_add_buttons)(self.list, self.hwnd, n, buttons.as_ptr()) >= 0
                {
                    self.thumbs_added.set(true);
                    return;
                }
                // Already added (or no button yet: then this fails too and
                // "TaskbarButtonCreated" tries again).
                if (self.vt().thumb_bar_update_buttons)(self.list, self.hwnd, n, buttons.as_ptr()) >= 0 {
                    self.thumbs_added.set(true);
                }
            }
        }
    }

    pub struct Taskbar {
        inner: Box<Inner>,
    }

    impl Taskbar {
        pub fn new(window: &Window, on_click: impl Fn(ThumbButton) + 'static) -> Option<Self> {
            let hwnd = window.hwnd() as Hwnd;
            let name = wide("TaskbarButtonCreated");
            // SAFETY: plain Win32/COM calls on the UI thread; results are checked.
            unsafe {
                // tao has usually initialized COM already (S_FALSE or another model): fine.
                CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
                let mut list: *mut c_void = std::ptr::null_mut();
                let hr = CoCreateInstance(
                    &CLSID_TASKBAR_LIST,
                    std::ptr::null_mut(),
                    CLSCTX_INPROC_SERVER,
                    &IID_ITASKBAR_LIST3,
                    &mut list,
                );
                if hr < 0 || list.is_null() {
                    eprintln!("[taskbar] ITaskbarList3 unavailable (0x{hr:08X})");
                    return None;
                }
                let list = list as *mut Com;
                if ((*(*list).vtbl).hr_init)(list) < 0 {
                    ((*(*list).vtbl).release)(list);
                    return None;
                }
                let inner = Box::new(Inner {
                    list,
                    hwnd,
                    button_created: RegisterWindowMessageW(name.as_ptr()),
                    progress: Cell::new(Progress::Hidden.quantized()),
                    playing: Cell::new(false),
                    thumbs_added: Cell::new(false),
                    icons: Cell::new(create_icons()),
                    on_click: Box::new(on_click),
                });
                SetWindowSubclass(hwnd, subclass_proc, SUBCLASS_ID, &*inner as *const Inner as usize);
                // The button usually exists already; otherwise "TaskbarButtonCreated" adds them.
                inner.sync_thumbs();
                Some(Self { inner })
            }
        }

        pub fn set_progress(&self, p: Progress) {
            let q = p.quantized();
            if q != self.inner.progress.get() {
                self.inner.progress.set(q);
                self.inner.apply_progress();
            }
        }

        /// Switches the middle thumbnail button between Play and Pause.
        pub fn set_playing(&self, playing: bool) {
            if playing != self.inner.playing.get() {
                self.inner.playing.set(playing);
                self.inner.sync_thumbs();
            }
        }
    }

    impl Drop for Taskbar {
        fn drop(&mut self) {
            // SAFETY: remove the hook first (fails silently if the window is already gone);
            // after that nothing accesses `inner` anymore.
            unsafe {
                RemoveWindowSubclass(self.inner.hwnd, subclass_proc, SUBCLASS_ID);
                ((*(*self.inner.list).vtbl).release)(self.inner.list);
            }
            destroy_icons(self.inner.icons.get());
        }
    }

    /// Whether `lparam` of WM_SETTINGCHANGE names the light/dark theme setting.
    unsafe fn is_color_set_change(lparam: isize) -> bool {
        if lparam == 0 {
            return false;
        }
        let expected = wide("ImmersiveColorSet");
        let s = lparam as *const u16;
        (0..expected.len()).all(|i| *s.add(i) == expected[i])
    }

    unsafe extern "system" fn subclass_proc(
        hwnd: Hwnd,
        msg: u32,
        wparam: usize,
        lparam: isize,
        id: usize,
        data: usize,
    ) -> isize {
        // SAFETY: `data` points to the `Inner` from `new`; the hook is removed before it is freed.
        let inner = &*(data as *const Inner);
        if msg == inner.button_created && msg != 0 {
            inner.thumbs_added.set(false);
            inner.apply_progress();
            inner.sync_thumbs();
        } else if msg == WM_COMMAND && (wparam >> 16) & 0xFFFF == THBN_CLICKED {
            let button = match (wparam & 0xFFFF) as u32 {
                ID_PREVIOUS => Some(ThumbButton::Previous),
                ID_PLAY_PAUSE => Some(ThumbButton::PlayPause),
                ID_NEXT => Some(ThumbButton::Next),
                _ => None,
            };
            if let Some(b) = button {
                (inner.on_click)(b);
                return 0;
            }
        } else if msg == WM_SETTINGCHANGE && is_color_set_change(lparam) {
            // Light/dark taskbar switched: redraw the symbols in the matching color.
            let old = inner.icons.replace(create_icons());
            inner.sync_thumbs();
            destroy_icons(old);
        } else if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, subclass_proc, id);
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_track() {
        assert_eq!(Progress::from_track(50.0, 200.0, true), Progress::Playing(0.25));
        assert_eq!(Progress::from_track(250.0, 200.0, false), Progress::Paused(1.0));
        assert_eq!(Progress::from_track(5.0, 0.0, true), Progress::Hidden);
        assert_eq!(Progress::from_track(5.0, f64::INFINITY, true), Progress::Hidden);
        assert_eq!(Progress::from_track(f64::NAN, 100.0, true), Progress::Hidden);
    }

    #[test]
    fn quantized_skips_tiny_changes() {
        assert_eq!(
            Progress::Playing(0.5).quantized(),
            Progress::Playing(0.500_01).quantized()
        );
        assert_ne!(Progress::Playing(0.5).quantized(), Progress::Paused(0.5).quantized());
    }

    #[test]
    fn glyphs_are_drawn() {
        for g in [Glyph::Previous, Glyph::Play, Glyph::Pause, Glyph::Next] {
            let a = glyph_alpha(g, 24);
            assert_eq!(a.len(), 24 * 24);
            // Corners empty, the center column of the symbol is covered somewhere, and
            // the edges are anti-aliased.
            assert_eq!((a[0], a[24 * 24 - 1]), (0, 0), "{g:?}");
            assert!(a.iter().filter(|&&v| v == 255).count() > 40, "{g:?}");
            assert!(a.iter().any(|&v| v > 0 && v < 255), "{g:?}");
        }
        // Pause has a gap in the middle, Play does not.
        let mid = |g| glyph_alpha(g, 16)[8 * 16 + 8];
        assert_eq!((mid(Glyph::Pause), mid(Glyph::Play)), (0, 255));
    }
}
