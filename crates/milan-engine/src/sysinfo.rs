//! R59: the figures of View › Window › Dashboard (VEGAS 23's system statistics): the processor's load and Milan Pro's
//! share of it (`GetSystemTimes`, `GetProcessTimes`), memory in use and Milan Pro's working set
//! (`GlobalMemoryStatusEx`, `GetProcessMemoryInfo`), the graphics adapters with their dedicated memory and what Milan
//! Pro uses of it (DXGI's `QueryVideoMemoryInfo`), free space on the drives the app writes to (`GetDiskFreeSpaceExW`)
//! and the disk frame cache's size. A `Sampler` reads them on a thread of its own about once a second, only while the
//! window asks for them, so the UI thread pays nothing but a copy. The arithmetic is pure and tested.
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Processor times (100 ns units, summed over the processors): the system's idle, kernel (idle included) and user
/// times, and this process's kernel + user time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CpuTimes {
    pub idle: u64,
    pub kernel: u64,
    pub user: u64,
    pub process: u64,
}

/// (the system's load, this process's share of the machine) in percent between samples `a` and `b`; None when no time
/// passed (or the counters went back).
pub fn cpu_percent(a: CpuTimes, b: CpuTimes) -> Option<(f32, f32)> {
    let total = (b.kernel + b.user).checked_sub(a.kernel + a.user).filter(|t| *t > 0)?;
    let idle = b.idle.checked_sub(a.idle)?;
    let app = b.process.checked_sub(a.process)?;
    let pct = |x: u64| (x as f64 / total as f64 * 100.0).clamp(0.0, 100.0) as f32;
    Some((pct(total.saturating_sub(idle)), pct(app)))
}

/// "512 MB", "1.5 GB", "2.00 TB": a size as the Dashboard shows it.
pub fn bytes_text(b: u64) -> String {
    const K: f64 = 1024.0;
    let f = b as f64;
    if f >= K * K * K * K {
        format!("{:.2} TB", f / (K * K * K * K))
    } else if f >= K * K * K {
        format!("{:.1} GB", f / (K * K * K))
    } else if f >= K * K {
        format!("{:.0} MB", f / (K * K))
    } else if f >= K {
        format!("{:.0} KB", f / K)
    } else {
        format!("{b} bytes")
    }
}

/// A graphics adapter: its name, dedicated memory, and (DXGI 1.4) what this process uses of its local memory and the
/// budget the system gives it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gpu {
    pub name: String,
    pub dedicated: u64,
    pub used: Option<u64>,
    pub budget: Option<u64>,
}

/// Free space where something is written: what it is ("Project", "Temp"), the folder, free and total bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct Disk {
    pub what: String,
    pub path: PathBuf,
    pub free: u64,
    pub total: u64,
}

/// One reading of everything.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub cpu: Option<f32>,
    pub cpu_app: Option<f32>,
    pub cores: usize,
    /// (in use, installed) physical memory.
    pub ram: Option<(u64, u64)>,
    pub ram_app: Option<u64>,
    pub gpus: Vec<Gpu>,
    pub disks: Vec<Disk>,
    /// Bytes in the disk frame cache's folder.
    pub disk_cache: Option<u64>,
    /// Readings taken so far (0: none yet).
    pub count: u64,
}

/// The adapter the UI is drawn on, as the app's painter reported it (wgpu's adapter info: name and backend).
static DISPLAY: Mutex<Option<String>> = Mutex::new(None);

pub fn set_display_adapter(s: String) {
    *DISPLAY.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
}

pub fn display_adapter() -> Option<String> {
    DISPLAY.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The bytes of the files directly in `dir` (the disk frame cache keeps one file per frame there).
pub fn folder_bytes(dir: &Path) -> Option<u64> {
    let rd = std::fs::read_dir(dir).ok()?;
    Some(rd.flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum())
}

#[cfg(windows)]
mod win {
    use super::{CpuTimes, Gpu};
    use std::path::Path;

    fn ft(f: windows_sys::Win32::Foundation::FILETIME) -> u64 {
        (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
    }

    pub(super) fn cpu_times() -> Option<CpuTimes> {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, GetSystemTimes};
        let z = || FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut idle, mut kernel, mut user) = (z(), z(), z());
        let (mut created, mut exited, mut pk, mut pu) = (z(), z(), z(), z());
        unsafe {
            if GetSystemTimes(&mut idle, &mut kernel, &mut user) == 0 {
                return None;
            }
            if GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut pk, &mut pu) == 0 {
                return None;
            }
        }
        Some(CpuTimes { idle: ft(idle), kernel: ft(kernel), user: ft(user), process: ft(pk) + ft(pu) })
    }

    pub(super) fn memory() -> (Option<(u64, u64)>, Option<u64>) {
        use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        let ram = (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then(|| (m.ullTotalPhys - m.ullAvailPhys, m.ullTotalPhys));
        let mut c: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let app = (unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) } != 0).then_some(c.WorkingSetSize as u64);
        (ram, app)
    }

    pub(super) fn disk(path: &Path) -> Option<(u64, u64)> {
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        // The nearest folder that exists (a project's folder may be gone; its drive is what matters).
        let dir = path.ancestors().find(|d| d.is_dir())?;
        let w: Vec<u16> = dir.as_os_str().encode_wide_z();
        let (mut free, mut total) = (0u64, 0u64);
        (unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) } != 0).then_some((free, total))
    }

    trait Wide {
        fn encode_wide_z(&self) -> Vec<u16>;
    }

    impl Wide for std::ffi::OsStr {
        fn encode_wide_z(&self) -> Vec<u16> {
            use std::os::windows::ffi::OsStrExt;
            self.encode_wide().chain([0]).collect()
        }
    }

    pub(super) fn gpus() -> Vec<Gpu> {
        use windows::Win32::Graphics::Dxgi::{
            CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3,
            IDXGIFactory1,
        };
        use windows::core::Interface;
        let mut out = Vec::new();
        unsafe {
            let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return out };
            for i in 0.. {
                let Ok(adapter) = factory.EnumAdapters1(i) else { break };
                let mut desc = Default::default();
                if adapter.GetDesc1(&mut desc).is_err() {
                    continue;
                }
                let desc: windows::Win32::Graphics::Dxgi::DXGI_ADAPTER_DESC1 = desc;
                if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                    continue;
                }
                let name =
                    String::from_utf16_lossy(&desc.Description[..desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len())]);
                let mut g = Gpu { name: name.trim().to_string(), dedicated: desc.DedicatedVideoMemory as u64, used: None, budget: None };
                if let Ok(a3) = adapter.cast::<IDXGIAdapter3>() {
                    let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                    if a3.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info).is_ok() {
                        (g.used, g.budget) = (Some(info.CurrentUsage), Some(info.Budget));
                    }
                }
                // The same adapter listed twice (one per output on some drivers): once.
                if !out.iter().any(|o: &Gpu| o.name == g.name && o.dedicated == g.dedicated) {
                    out.push(g);
                }
            }
        }
        out
    }
}

/// Take one reading (`prev`: the last reading's processor times, for the load since then). Blocks for a few
/// milliseconds: call it off the UI thread.
pub fn sample(prev: Option<CpuTimes>, dirs: &[(String, PathBuf)], cache_dir: Option<&Path>) -> (Snapshot, Option<CpuTimes>) {
    let mut s = Snapshot { cores: std::thread::available_parallelism().map_or(1, |n| n.get()), ..Default::default() };
    #[cfg(windows)]
    let now = {
        let now = win::cpu_times();
        if let Some((sys, app)) = prev.zip(now).and_then(|(a, b)| cpu_percent(a, b)) {
            (s.cpu, s.cpu_app) = (Some(sys), Some(app));
        }
        (s.ram, s.ram_app) = win::memory();
        s.gpus = win::gpus();
        for (what, path) in dirs {
            if let Some((free, total)) = win::disk(path) {
                s.disks.push(Disk { what: what.clone(), path: path.clone(), free, total });
            }
        }
        now
    };
    #[cfg(not(windows))]
    let now = {
        let _ = (prev, dirs);
        None
    };
    s.disk_cache = cache_dir.and_then(folder_bytes);
    (s, now)
}

/// What the sampling thread shares with the window.
#[derive(Default)]
struct Shared {
    snap: Snapshot,
    /// Readings are taken until then (the window asks again every frame it is drawn).
    wanted_until: Option<Instant>,
    dirs: Vec<(String, PathBuf)>,
    cache_dir: Option<PathBuf>,
}

/// The Dashboard's readings: a "milan-dashboard" thread, started the first time they are wanted, reads them about
/// once a second while they are wanted (and sleeps otherwise); it ends with the sampler.
#[derive(Default)]
pub struct Sampler {
    shared: Arc<Mutex<Shared>>,
    started: bool,
}

/// Readings are taken for this long after the window last asked.
const KEEP: Duration = Duration::from_secs(3);

impl Sampler {
    /// The window is on screen: keep reading, for the drives `dirs` (what, folder) and the disk cache in `cache_dir`.
    pub fn want(&mut self, dirs: Vec<(String, PathBuf)>, cache_dir: Option<PathBuf>, ctx: &crate::Repaint) {
        {
            let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            s.wanted_until = Some(Instant::now() + KEEP);
            (s.dirs, s.cache_dir) = (dirs, cache_dir);
        }
        if self.started {
            return;
        }
        self.started = true;
        let weak = Arc::downgrade(&self.shared);
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new().name("milan-dashboard".into()).spawn(move || {
            let mut prev = None;
            let mut n = 0u64;
            loop {
                let Some(shared) = weak.upgrade() else { return };
                let (want, dirs, cache) = {
                    let s = shared.lock().unwrap_or_else(|e| e.into_inner());
                    (s.wanted_until.is_some_and(|t| t > Instant::now()), s.dirs.clone(), s.cache_dir.clone())
                };
                drop(shared);
                if want {
                    // The cache folder can hold thousands of files: counted every fifth reading.
                    let (mut snap, now) = sample(prev, &dirs, cache.as_deref().filter(|_| n % 5 == 0));
                    prev = now;
                    n += 1;
                    let Some(shared) = weak.upgrade() else { return };
                    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                    if snap.disk_cache.is_none() && cache.is_some() {
                        snap.disk_cache = s.snap.disk_cache;
                    }
                    snap.count = s.snap.count + 1;
                    s.snap = snap;
                    drop(s);
                    ctx.request_repaint();
                } else {
                    // Asleep: the next reading after a pause starts the load over.
                    prev = None;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        });
    }

    /// The latest reading.
    pub fn snapshot(&self) -> Snapshot {
        self.shared.lock().unwrap_or_else(|e| e.into_inner()).snap.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processor_load_between_samples() {
        let a = CpuTimes { idle: 1_000, kernel: 2_000, user: 1_000, process: 100 };
        // 1 000 units passed: 250 idle, so 75 % busy; the process used 100 of them.
        let b = CpuTimes { idle: 1_250, kernel: 2_600, user: 1_400, process: 200 };
        assert_eq!(cpu_percent(a, b), Some((75.0, 10.0)));
        assert_eq!(cpu_percent(a, a), None, "no time passed");
        assert_eq!(cpu_percent(b, a), None, "counters went back");
    }

    #[test]
    fn sizes_as_text() {
        assert_eq!(bytes_text(512), "512 bytes");
        assert_eq!(bytes_text(512 << 20), "512 MB");
        assert_eq!(bytes_text(3 << 29), "1.5 GB");
        assert_eq!(bytes_text(2 << 40), "2.00 TB");
    }

    /// A real reading on this machine (no device opened): memory and the temp folder's drive are there, the load
    /// appears from the second reading, the cache folder is counted.
    #[test]
    fn a_reading_of_this_machine() {
        let dir = std::env::temp_dir().join("milan-agent").join("r59b").join(format!("cache-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.raw"), [0u8; 1000]).unwrap();
        let dirs = vec![("Temp".to_string(), std::env::temp_dir())];
        let (first, t) = sample(None, &dirs, Some(&dir));
        assert!(first.cpu.is_none() && first.cores >= 1 && first.disk_cache == Some(1000));
        if cfg!(windows) {
            let (used, total) = first.ram.expect("memory");
            assert!(used > 0 && used <= total && first.ram_app.is_some_and(|w| w > 0));
            assert!(first.disks.len() == 1 && first.disks[0].free <= first.disks[0].total);
            std::thread::sleep(Duration::from_millis(50));
            let (second, _) = sample(t, &dirs, None);
            assert!(second.cpu.is_some_and(|c| (0.0..=100.0).contains(&c)), "{second:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
