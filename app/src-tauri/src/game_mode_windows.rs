use super::{GpuUse, HEAVY_GPU_PERCENT, Trigger, Window, full_screen_trigger, graphics_trigger};
use std::mem::{MaybeUninit, size_of};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    System::{
        Performance::{
            PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PdhAddEnglishCounterW, PdhCloseQuery,
            PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
        },
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
    UI::WindowsAndMessaging::{
        GWL_STYLE, GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow,
        GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        IsZoomed, WS_CAPTION, WS_THICKFRAME,
    },
};

pub struct Detector {
    own_pid: u32,
    counters: Option<Counters>,
}

impl Detector {
    pub fn new() -> Self {
        Self {
            own_pid: std::process::id(),
            counters: Counters::new(),
        }
    }

    /// One reading: the program that looks like a game now, if any. `server_writing`: see
    /// [`graphics_trigger`].
    pub fn read(&mut self, server_writing: bool) -> Option<Option<Trigger>> {
        let uses = self
            .counters
            .as_mut()
            .map(|c| c.heavy(self.own_pid))
            .unwrap_or_default();
        Some(full_screen(self.own_pid).or_else(|| graphics_trigger(&uses, server_writing)))
    }
}

/// Describes the foreground window; the rule in `game_mode.rs` decides.
fn full_screen(own_pid: u32) -> Option<Trigger> {
    unsafe {
        let window = GetForegroundWindow();
        if window.is_null()
            || window == GetDesktopWindow()
            || window == GetShellWindow()
            || IsWindowVisible(window) == 0
            || IsIconic(window) != 0
        {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        if pid == 0 {
            return None;
        }
        let style = GetWindowLongW(window, GWL_STYLE) as u32;
        let mut bounds = RECT::default();
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // Compare the window only with the full bounds of its own monitor.
        let covers_monitor = GetWindowRect(window, &mut bounds) != 0
            && GetMonitorInfoW(monitor, &mut info) != 0
            && bounds.left <= info.rcMonitor.left
            && bounds.top <= info.rcMonitor.top
            && bounds.right >= info.rcMonitor.right
            && bounds.bottom >= info.rcMonitor.bottom;
        if !covers_monitor {
            return None;
        }
        let mut class = [0u16; 256];
        let len = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
        let class = String::from_utf16_lossy(&class[..len.max(0) as usize]);
        let image = image_path(pid);
        full_screen_trigger(&Window {
            image: image.as_deref(),
            class: &class,
            own: pid == own_pid,
            covers_monitor,
            has_title_bar: style & WS_CAPTION == WS_CAPTION,
            maximised: IsZoomed(window) != 0,
            resizable: style & WS_THICKFRAME != 0,
        })
    }
}

struct Counters {
    query: HANDLE,
    engine: HANDLE,
}

impl Counters {
    fn new() -> Option<Self> {
        unsafe {
            let mut query = null_mut();
            if PdhOpenQueryW(null(), 0, &mut query) != 0 {
                return None;
            }
            let mut counters = Self {
                query,
                engine: null_mut(),
            };
            let counter: Vec<u16> = r"\GPU Engine(*)\Utilization Percentage"
                .encode_utf16()
                .chain([0])
                .collect();
            (PdhAddEnglishCounterW(query, counter.as_ptr(), 0, &mut counters.engine) == 0)
                .then_some(counters)
        }
    }

    fn heavy(&mut self, own_pid: u32) -> Vec<GpuUse> {
        unsafe {
            let mut front_pid = 0;
            let window = GetForegroundWindow();
            if !window.is_null() {
                GetWindowThreadProcessId(window, &mut front_pid);
            }
            if PdhCollectQueryData(self.query) != 0 {
                return Vec::new();
            }
            let mut bytes = 0;
            let mut count = 0;
            let _ = PdhGetFormattedCounterArrayW(
                self.engine,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                null_mut(),
            );
            if bytes == 0 || bytes > 8 * 1024 * 1024 {
                return Vec::new();
            }
            type Item = PDH_FMT_COUNTERVALUE_ITEM_W;
            let mut storage =
                vec![MaybeUninit::<Item>::uninit(); (bytes as usize).div_ceil(size_of::<Item>())];
            let items = storage.as_mut_ptr().cast::<Item>();
            if PdhGetFormattedCounterArrayW(
                self.engine,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                items,
            ) != 0
            {
                return Vec::new();
            }
            std::slice::from_raw_parts(items, count as usize)
                .iter()
                .filter_map(|item| {
                    let value = item.FmtValue;
                    if value.CStatus > 1
                        || value.Anonymous.doubleValue < HEAVY_GPU_PERCENT
                        || item.szName.is_null()
                    {
                        return None;
                    }
                    // PDH's GPU Engine counter names begin with pid_<number>_.
                    let start = item.szName;
                    let length = (0..256)
                        .take_while(|offset| *start.add(*offset) != 0)
                        .count();
                    let instance =
                        String::from_utf16_lossy(std::slice::from_raw_parts(start, length));
                    let pid = instance
                        .strip_prefix("pid_")
                        .and_then(|name| name.split('_').next())
                        .and_then(|pid| pid.parse::<u32>().ok())?;
                    Some(GpuUse {
                        image: image_path(pid)?,
                        own: pid == own_pid,
                        foreground: pid == front_pid,
                        percent: value.Anonymous.doubleValue,
                    })
                })
                .collect()
        }
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// The process's program file, if Windows will say.
fn image_path(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut image = [0u16; 1024];
        let mut len = image.len() as u32;
        let found = QueryFullProcessImageNameW(process, 0, image.as_mut_ptr(), &mut len) != 0;
        CloseHandle(process);
        found.then(|| String::from_utf16_lossy(&image[..len as usize]))
    }
}
