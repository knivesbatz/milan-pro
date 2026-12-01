//! R59: the CD drives, through Windows. Burning goes through IMAPI2 (COM: `MsftDiscMaster2` lists the recorders,
//! `MsftDiscFormat2TrackAtOnce` writes a track at a time, `MsftRawCDImageCreator` + `MsftDiscFormat2RawCD` write a
//! disc at once); reading a disc goes through the CD-ROM class driver's IOCTLs on `\\.\X:` (READ_TOC_EX for the table
//! of contents, RAW_READ for CD-DA sectors). Kept thin: what can be worked out without a drive is in `cd` and tested
//! there. Nothing here runs in tests (the app calls it only with devices on, never headless or in the screenshot
//! harness), and nothing here ejects a disc. Other platforms: no drives.
use std::path::Path;
use super::{BurnPlan, DiscTrack, SECTOR_BYTES};

/// A CD/DVD writer IMAPI2 found.
#[derive(Clone, Debug, PartialEq)]
pub struct Recorder {
    /// IMAPI2's unique id (what `burn` opens).
    pub id: String,
    /// "E: HL-DT-ST DVDRAM GH24NSD1".
    pub name: String,
    /// None when a blank or appendable CD-R/RW is in it and a burn can start; else why not.
    pub not_ready: Option<String>,
    /// Free sectors on the disc in it (Track-at-Once's count; 0 without one).
    pub free: u32,
}

/// What `burn` reports while it works: (fraction done, what it is doing).
pub type Report<'a> = &'a dyn Fn(f64, &str);

/// The burn's options (Preferences › CD Settings).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BurnOpts {
    /// Write speed in CD "x" (75 sectors a second each); 0 = the drive's fastest.
    pub speed: u32,
    /// Buffer underrun protection (BURN-Proof and the like) on.
    pub underrun_protection: bool,
    /// Track-at-Once: close (finalize) the disc, so CD players read it; off, more tracks can be added later.
    pub close_disc: bool,
}

/// The CD drives' letters ("D:"), by Windows' drive types. No drive is opened.
pub fn cd_drives() -> Vec<String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
        const DRIVE_CDROM: u32 = 5;
        let mask = unsafe { GetLogicalDrives() };
        (0..26u8)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| format!("{}:", (b'A' + i) as char))
            .filter(|d| {
                let root: Vec<u16> = format!("{d}\\").encode_utf16().chain([0]).collect();
                unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_CDROM }
            })
            .collect()
    }
    #[cfg(not(windows))]
    Vec::new()
}

#[cfg(windows)]
mod win {
    use super::*;
    use windows::Win32::Foundation::{VARIANT_BOOL, VARIANT_FALSE, VARIANT_TRUE};
    use windows::Win32::Storage::Imapi::*;
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IStream};
    use windows::core::{BSTR, Interface};

    fn vb(b: bool) -> VARIANT_BOOL {
        if b { VARIANT_TRUE } else { VARIANT_FALSE }
    }

    fn e(what: &str) -> impl Fn(windows::core::Error) -> String + '_ {
        move |x| format!("{what}: {}", x.message())
    }

    /// COM on this thread (the multithreaded apartment) for as long as it lives.
    pub(super) struct Com(bool);

    impl Com {
        pub(super) fn init() -> Self {
            Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    /// The drive letter of an IMAPI2 volume name (`\\?\Volume{...}\`).
    fn letter(volume: &str) -> Option<String> {
        use windows_sys::Win32::Storage::FileSystem::GetVolumePathNamesForVolumeNameW;
        let mut name: Vec<u16> = volume.encode_utf16().collect();
        if name.last() != Some(&(b'\\' as u16)) {
            name.push(b'\\' as u16);
        }
        name.push(0);
        let mut buf = vec![0u16; 1024];
        let mut len = 0u32;
        let ok = unsafe { GetVolumePathNamesForVolumeNameW(name.as_ptr(), buf.as_mut_ptr(), buf.len() as u32, &mut len) };
        if ok == 0 {
            return None;
        }
        let first: String = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]);
        (!first.is_empty()).then(|| first.trim_end_matches('\\').to_string())
    }

    fn recorder(id: &str) -> Result<IDiscRecorder2, String> {
        unsafe {
            let r: IDiscRecorder2 = CoCreateInstance(&MsftDiscRecorder2, None, CLSCTX_ALL).map_err(e("IMAPI2 recorder"))?;
            r.InitializeDiscRecorder(&BSTR::from(id)).map_err(e("Cannot open the drive"))?;
            Ok(r)
        }
    }

    pub(super) fn recorders() -> Result<Vec<Recorder>, String> {
        let _com = Com::init();
        unsafe {
            let master: IDiscMaster2 =
                CoCreateInstance(&MsftDiscMaster2, None, CLSCTX_ALL).map_err(e("IMAPI2 (Windows' disc burning) is not available"))?;
            if master.IsSupportedEnvironment().map_err(e("IMAPI2"))? != VARIANT_TRUE {
                return Ok(Vec::new());
            }
            let mut out = Vec::new();
            for i in 0..master.Count().map_err(e("IMAPI2"))? {
                let Ok(id) = master.get_Item(i) else { continue };
                let id = id.to_string();
                let Ok(r) = recorder(&id) else { continue };
                let product = format!(
                    "{} {}",
                    r.VendorId().map(|b| b.to_string()).unwrap_or_default().trim(),
                    r.ProductId().map(|b| b.to_string()).unwrap_or_default().trim()
                );
                let at = r.VolumeName().ok().and_then(|v| letter(&v.to_string())).unwrap_or_default();
                let name = format!("{at} {}", product.trim()).trim().to_string();
                let tao: IDiscFormat2TrackAtOnce = CoCreateInstance(&MsftDiscFormat2TrackAtOnce, None, CLSCTX_ALL).map_err(e("IMAPI2"))?;
                let (not_ready, free) = if tao.IsRecorderSupported(&r).unwrap_or(VARIANT_FALSE) != VARIANT_TRUE {
                    (Some("this drive cannot write audio CDs".to_string()), 0)
                } else if tao.IsCurrentMediaSupported(&r).unwrap_or(VARIANT_FALSE) != VARIANT_TRUE {
                    (Some("no blank CD-R or CD-RW in the drive".to_string()), 0)
                } else {
                    let _ = tao.SetRecorder(&r);
                    let free = tao.FreeSectorsOnMedia().unwrap_or(0).max(0) as u32;
                    ((free == 0).then(|| "the disc in the drive is full or closed".to_string()), free)
                };
                out.push(Recorder { id, name, not_ready, free });
            }
            Ok(out)
        }
    }

    /// A read-only IStream on `path` (shlwapi's file stream).
    fn stream(path: &Path) -> Result<IStream, String> {
        use windows_sys::Win32::UI::Shell::SHCreateStreamOnFileEx;
        const STGM_READ_SHARE_DENY_WRITE: u32 = 0x20;
        let w: Vec<u16> = path.as_os_str().encode_wide_z();
        let mut p = std::ptr::null_mut();
        let hr = unsafe { SHCreateStreamOnFileEx(w.as_ptr(), STGM_READ_SHARE_DENY_WRITE, 0, 0, std::ptr::null_mut(), &mut p) };
        if hr < 0 || p.is_null() {
            return Err(format!("Cannot open {} for the burn (0x{hr:08X})", path.display()));
        }
        Ok(unsafe { IStream::from_raw(p) })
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

    pub(super) fn burn(
        id: &str,
        plan: &BurnPlan,
        images: &[std::path::PathBuf],
        o: BurnOpts,
        report: Report,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let _com = Com::init();
        let client = BSTR::from("Milan Pro");
        let speed = if o.speed > 0 { o.speed as i32 * 75 } else { -1 };
        unsafe {
            let r = recorder(id)?;
            match plan.mode {
                super::super::BurnMode::TrackAtOnce => {
                    let tao: IDiscFormat2TrackAtOnce = CoCreateInstance(&MsftDiscFormat2TrackAtOnce, None, CLSCTX_ALL).map_err(e("IMAPI2"))?;
                    tao.SetRecorder(&r).map_err(e("The drive"))?;
                    tao.SetClientName(&client).map_err(e("IMAPI2"))?;
                    tao.SetBufferUnderrunFreeDisabled(vb(!o.underrun_protection)).map_err(e("IMAPI2"))?;
                    tao.SetDoNotFinalizeMedia(vb(!o.close_disc)).map_err(e("IMAPI2"))?;
                    let _ = tao.SetWriteSpeed(speed, VARIANT_FALSE);
                    report(0.0, "Preparing the disc");
                    tao.PrepareMedia().map_err(e("Cannot prepare the disc"))?;
                    let mut res = Ok(());
                    for (k, img) in images.iter().enumerate() {
                        if cancelled() {
                            res = Err("Cancelled".to_string());
                            break;
                        }
                        report(k as f64 / images.len() as f64, &format!("Writing track {} of {}", k + 1, images.len()));
                        if let Err(x) = stream(img).and_then(|s| tao.AddAudioTrack(&s).map_err(e(&format!("Cannot write track {}", k + 1)))) {
                            res = Err(x);
                            break;
                        }
                    }
                    report(1.0, if o.close_disc { "Closing the disc" } else { "Finishing" });
                    let released = tao.ReleaseMedia().map_err(e("Cannot finish the disc"));
                    res.and(released)
                }
                super::super::BurnMode::DiscAtOnce => {
                    report(0.0, "Building the disc image");
                    let raw: IRawCDImageCreator = CoCreateInstance(&MsftRawCDImageCreator, None, CLSCTX_ALL).map_err(e("IMAPI2"))?;
                    let fmt: IDiscFormat2RawCD = CoCreateInstance(&MsftDiscFormat2RawCD, None, CLSCTX_ALL).map_err(e("IMAPI2"))?;
                    fmt.SetRecorder(&r).map_err(e("The drive"))?;
                    // The drive's sector type: P and Q subcode only where it takes it, else raw subcode.
                    let ty = [IMAPI_FORMAT2_RAW_CD_SUBCODE_PQ_ONLY, IMAPI_FORMAT2_RAW_CD_SUBCODE_IS_RAW]
                        .into_iter()
                        .find(|&t| fmt.SetRequestedSectorType(t).is_ok())
                        .ok_or("This drive cannot write a disc at once (no raw sector type it takes).")?;
                    raw.SetResultingImageType(ty).map_err(e("IMAPI2"))?;
                    raw.SetStartingTrackNumber(plan.tracks.first().map_or(1, |t| t.number) as i32).map_err(e("IMAPI2"))?;
                    if !plan.upc.is_empty() {
                        raw.SetMediaCatalogNumber(&BSTR::from(plan.upc.as_str())).map_err(e("The UPC"))?;
                    }
                    for (t, img) in plan.tracks.iter().zip(images) {
                        let n = raw.AddTrack(IMAPI_CD_SECTOR_AUDIO, &stream(img)?).map_err(e(&format!("Track {}", t.number)))?;
                        let info = raw.get_TrackInfo(n).map_err(e("IMAPI2"))?;
                        if !t.isrc.is_empty() {
                            info.SetISRC(&BSTR::from(t.isrc.as_str())).map_err(e(&format!("Track {}'s ISRC", t.number)))?;
                        }
                        let copy = if t.protect { IMAPI_CD_TRACK_DIGITAL_COPY_PROHIBITED } else { IMAPI_CD_TRACK_DIGITAL_COPY_PERMITTED };
                        info.SetDigitalAudioCopySetting(copy).map_err(e("IMAPI2"))?;
                        info.SetAudioHasPreemphasis(vb(t.emphasis)).map_err(e("IMAPI2"))?;
                        for &i in &t.indexes {
                            info.AddTrackIndex(i as i32).map_err(e(&format!("Track {}'s index", t.number)))?;
                        }
                    }
                    let image = raw.CreateResultImage().map_err(e("Cannot build the disc image"))?;
                    if cancelled() {
                        return Err("Cancelled".into());
                    }
                    fmt.SetClientName(&client).map_err(e("IMAPI2"))?;
                    fmt.SetBufferUnderrunFreeDisabled(vb(!o.underrun_protection)).map_err(e("IMAPI2"))?;
                    let _ = fmt.SetWriteSpeed(speed, VARIANT_FALSE);
                    report(0.0, "Preparing the disc");
                    fmt.PrepareMedia().map_err(e("Cannot prepare the disc"))?;
                    report(0.05, "Writing the disc (Disc-at-Once: one pass)");
                    let written = fmt.WriteMedia(&image).map_err(e("Cannot write the disc"));
                    report(1.0, "Closing the disc");
                    let released = fmt.ReleaseMedia().map_err(e("Cannot finish the disc"));
                    written.and(released)
                }
            }
        }
    }

    // ---- Reading a disc ----

    const IOCTL_CDROM_READ_TOC_EX: u32 = 0x0002_4054;
    const IOCTL_CDROM_RAW_READ: u32 = 0x0002_403E;
    /// RAW_READ_INFO's TrackMode for CD-DA.
    const CDDA: u32 = 2;
    /// Sectors per RAW_READ (under the 64 KB a transfer may hold).
    const CHUNK: u32 = 20;

    pub(super) struct Drive(windows_sys::Win32::Foundation::HANDLE);

    impl Drop for Drive {
        fn drop(&mut self) {
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
        }
    }

    impl Drive {
        pub(super) fn open(letter: &str) -> Result<Self, String> {
            use windows_sys::Win32::Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE};
            use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
            let path: Vec<u16> = format!(r"\\.\{}", letter.trim_end_matches('\\')).encode_utf16().chain([0]).collect();
            let h = unsafe {
                CreateFileW(path.as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut())
            };
            if h == INVALID_HANDLE_VALUE {
                return Err(format!("Cannot open drive {letter}: {}", std::io::Error::last_os_error()));
            }
            Ok(Drive(h))
        }

        fn ioctl(&self, code: u32, input: &[u8], out: &mut [u8]) -> Result<usize, std::io::Error> {
            use windows_sys::Win32::System::IO::DeviceIoControl;
            let mut got = 0u32;
            let ok = unsafe {
                DeviceIoControl(
                    self.0,
                    code,
                    input.as_ptr().cast(),
                    input.len() as u32,
                    out.as_mut_ptr().cast(),
                    out.len() as u32,
                    &mut got,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 { Err(std::io::Error::last_os_error()) } else { Ok(got as usize) }
        }

        pub(super) fn toc(&self) -> Result<Vec<u8>, String> {
            // CDROM_READ_TOC_EX: Format = TOC (0), Msf = 0 (LBA addresses), SessionTrack = 1.
            let req = [0u8, 1, 0, 0];
            let mut out = vec![0u8; 4 + 100 * 8];
            match self.ioctl(IOCTL_CDROM_READ_TOC_EX, &req, &mut out) {
                Ok(n) => {
                    out.truncate(n);
                    Ok(out)
                }
                // ERROR_NOT_READY: the tray is empty (or still reading the disc).
                Err(x) if x.raw_os_error() == Some(21) => Err("There is no disc in the drive.".into()),
                Err(x) => Err(format!("Cannot read the disc's table of contents: {x}")),
            }
        }

        /// `count` CD-DA sectors from `lba` into `out` (2352 bytes each), retried once sector by sector.
        pub(super) fn read(&self, lba: u32, count: u32, out: &mut [u8]) -> Result<(), String> {
            let info = |lba: u32, n: u32| {
                // RAW_READ_INFO: DiskOffset (LARGE_INTEGER, bytes at 2048 per sector), SectorCount, TrackMode.
                let mut b = [0u8; 16];
                b[..8].copy_from_slice(&(lba as i64 * 2048).to_le_bytes());
                b[8..12].copy_from_slice(&n.to_le_bytes());
                b[12..16].copy_from_slice(&CDDA.to_le_bytes());
                b
            };
            let n = count as usize * SECTOR_BYTES;
            if self.ioctl(IOCTL_CDROM_RAW_READ, &info(lba, count), &mut out[..n]).is_ok() {
                return Ok(());
            }
            for k in 0..count {
                let at = k as usize * SECTOR_BYTES;
                self.ioctl(IOCTL_CDROM_RAW_READ, &info(lba + k, 1), &mut out[at..at + SECTOR_BYTES])
                    .map_err(|x| format!("Cannot read sector {} of the disc: {x}", lba + k))?;
            }
            Ok(())
        }
    }

    pub(super) const RIP_CHUNK: u32 = CHUNK;
}

/// The writers IMAPI2 finds, each with whether a burn can start on it. Empty when there is none (or IMAPI2 is not
/// there: an error then).
pub fn recorders() -> Result<Vec<Recorder>, String> {
    #[cfg(windows)]
    return win::recorders();
    #[cfg(not(windows))]
    Ok(Vec::new())
}

/// Burn the track images `images` of `plan` on the recorder `id`. Blocks until the disc is written (run it on a thread
/// of its own); `report` hears the progress, `cancelled` is asked between tracks.
pub fn burn(
    id: &str,
    plan: &BurnPlan,
    images: &[std::path::PathBuf],
    o: BurnOpts,
    report: Report,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), String> {
    #[cfg(windows)]
    return win::burn(id, plan, images, o, report, cancelled);
    #[cfg(not(windows))]
    {
        let _ = (id, plan, images, o, report, cancelled);
        Err("Burning CDs needs Windows.".into())
    }
}

/// The tracks of the disc in drive `letter` ("D:"); an error says there is no disc, or what went wrong.
pub fn read_toc(letter: &str) -> Result<Vec<DiscTrack>, String> {
    #[cfg(windows)]
    return super::parse_toc(&win::Drive::open(letter)?.toc()?).map_err(|e| format!("The disc in {letter}: {e}"));
    #[cfg(not(windows))]
    {
        let _ = letter;
        Err("Reading CDs needs Windows.".into())
    }
}

/// Rip audio track `t` of the disc in `letter` to the WAV `out` (44.1 kHz 16-bit stereo); `report` hears the fraction
/// done, `cancelled` stops it (the partial file is deleted).
pub fn rip(letter: &str, t: &DiscTrack, out: &Path, report: &dyn Fn(f64), cancelled: &dyn Fn() -> bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::io::Write;
        let d = win::Drive::open(letter)?;
        let part = out.with_extension("wav.partial");
        let write = || -> Result<(), String> {
            let mut w = std::io::BufWriter::new(std::fs::File::create(&part).map_err(|e| format!("Cannot write {}: {e}", part.display()))?);
            let bytes = t.sectors as u64 * SECTOR_BYTES as u64;
            let len = u32::try_from(bytes).map_err(|_| "the track is too long for a WAV file".to_string())?;
            w.write_all(&super::wav_header(len)).map_err(|e| e.to_string())?;
            let mut buf = vec![0u8; win::RIP_CHUNK as usize * SECTOR_BYTES];
            let mut done = 0;
            while done < t.sectors {
                if cancelled() {
                    return Err("Cancelled".into());
                }
                let n = win::RIP_CHUNK.min(t.sectors - done);
                d.read(t.start + done, n, &mut buf)?;
                w.write_all(&buf[..n as usize * SECTOR_BYTES]).map_err(|e| e.to_string())?;
                done += n;
                report(done as f64 / t.sectors as f64);
            }
            w.flush().map_err(|e| e.to_string())
        };
        match write() {
            Ok(()) => std::fs::rename(&part, out).map_err(|e| format!("Cannot write {}: {e}", out.display())),
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                Err(e)
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (letter, t, out, report, cancelled);
        Err("Reading CDs needs Windows.".into())
    }
}
