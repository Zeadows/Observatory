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
        GWL_STYLE, GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetWindowLongW,
        GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_CAPTION,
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

    pub fn active(&mut self) -> Option<bool> {
        Some(
            full_screen(self.own_pid)
                || self
                    .counters
                    .as_mut()
                    .is_some_and(|c| c.heavy(self.own_pid)),
        )
    }
}

fn full_screen(own_pid: u32) -> bool {
    // Only compare a borderless visible window with the full bounds of its own monitor.
    // The desktop, taskbar shell, Observatory main window and its pop-out are excluded.
    unsafe {
        let window = GetForegroundWindow();
        if window.is_null()
            || window == GetDesktopWindow()
            || window == GetShellWindow()
            || IsWindowVisible(window) == 0
            || IsIconic(window) != 0
        {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        if pid == 0
            || pid == own_pid
            || GetWindowLongW(window, GWL_STYLE) as u32 & WS_CAPTION == WS_CAPTION
        {
            return false;
        }
        let mut bounds = RECT::default();
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetWindowRect(window, &mut bounds) != 0
            && GetMonitorInfoW(monitor, &mut info) != 0
            && bounds.left <= info.rcMonitor.left
            && bounds.top <= info.rcMonitor.top
            && bounds.right >= info.rcMonitor.right
            && bounds.bottom >= info.rcMonitor.bottom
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

    fn heavy(&mut self, own_pid: u32) -> bool {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return false;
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
                return false;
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
                return false;
            }
            std::slice::from_raw_parts(items, count as usize)
                .iter()
                .any(|item| {
                    let value = item.FmtValue;
                    if value.CStatus > 1
                        || value.Anonymous.doubleValue < 75.0
                        || item.szName.is_null()
                    {
                        return false;
                    }
                    // PDH's GPU Engine counter names begin with pid_<number>_.
                    let start = item.szName;
                    let length = (0..256)
                        .take_while(|offset| *start.add(*offset) != 0)
                        .count();
                    let instance =
                        String::from_utf16_lossy(std::slice::from_raw_parts(start, length));
                    instance
                        .strip_prefix("pid_")
                        .and_then(|name| name.split('_').next())
                        .and_then(|pid| pid.parse::<u32>().ok())
                        .is_some_and(|pid| pid != own_pid && graphics_process(pid))
                })
        }
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

// Use the image name only to exclude this app's renderer and the local inference runtime.
fn graphics_process(pid: u32) -> bool {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let mut image = [0u16; 1024];
        let mut len = image.len() as u32;
        let found = QueryFullProcessImageNameW(process, 0, image.as_mut_ptr(), &mut len) != 0;
        CloseHandle(process);
        if !found {
            return false;
        }
        let image = String::from_utf16_lossy(&image[..len as usize]).to_ascii_lowercase();
        let name = image.rsplit('\\').next().unwrap_or_default();
        !name.starts_with("ollama") && name != "msedgewebview2.exe"
    }
}
