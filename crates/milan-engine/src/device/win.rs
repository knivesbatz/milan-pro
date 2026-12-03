//! R59: the devices, through Windows. Removable drives by Windows' drive types (a drive with no medium in it, an empty
//! card reader slot, is left out); portable devices through Windows Portable Devices (COM: `PortableDeviceManager`
//! lists them, `PortableDeviceFTM` opens one read-only, its content is enumerated from the `DEVICE` object down, and a
//! file object is read through its default resource's stream). A portable device whose protocol is mass storage
//! ("MSC:") is a drive already, and is left out. Kept thin and untested here (no device is touched in tests or the
//! screenshot harness: the app calls this only with devices on). Other platforms: no devices.
use super::{Device, DeviceFile};

#[cfg(windows)]
mod imp {
    use super::super::{DeviceKind, MAX_DEPTH, Source, is_media};
    use super::{Device, DeviceFile};
    use windows::Win32::Devices::PortableDevices::*;
    use windows::Win32::Foundation::S_OK;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IStream, STGM_READ,
    };
    use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
    use windows::core::{HSTRING, PWSTR, w};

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

    unsafe fn take(p: PWSTR) -> String {
        if p.is_null() {
            return String::new();
        }
        let s = unsafe { p.to_string() }.unwrap_or_default();
        unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
        s
    }

    pub(super) fn removable_drives() -> Vec<Device> {
        use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
        use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
        const DRIVE_REMOVABLE: u32 = 2;
        // An empty card-reader slot would otherwise pop a system "No Disk" box (which takes focus) on this thread.
        let mut previous = 0u32;
        let set = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, &mut previous) } != 0;
        let mask = unsafe { GetLogicalDrives() };
        let mut out = Vec::new();
        for i in (0..26u8).filter(|i| mask & (1 << i) != 0) {
            let letter = format!("{}:", (b'A' + i) as char);
            let root: Vec<u16> = format!("{letter}\\").encode_utf16().chain([0]).collect();
            if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_REMOVABLE {
                continue;
            }
            let mut label = [0u16; 261];
            let ok = unsafe {
                GetVolumeInformationW(
                    root.as_ptr(),
                    label.as_mut_ptr(),
                    label.len() as u32,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    0,
                )
            };
            if ok == 0 {
                continue; // no medium in it
            }
            let label = String::from_utf16_lossy(&label[..label.iter().position(|&c| c == 0).unwrap_or(0)]);
            let name = if label.trim().is_empty() { format!("Removable Disk ({letter})") } else { format!("{} ({letter})", label.trim()) };
            out.push(Device { id: letter, name, kind: DeviceKind::Drive });
        }
        if set {
            unsafe { SetThreadErrorMode(previous, std::ptr::null_mut()) };
        }
        out
    }

    /// The client information WPD wants when a device is opened: Milan Pro, read access only.
    fn client() -> Result<IPortableDeviceValues, String> {
        unsafe {
            let v: IPortableDeviceValues =
                CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER).map_err(e("Windows Portable Devices"))?;
            v.SetStringValue(&WPD_CLIENT_NAME, w!("Milan Pro")).map_err(e("Windows Portable Devices"))?;
            v.SetUnsignedIntegerValue(&WPD_CLIENT_MAJOR_VERSION, 1).map_err(e("Windows Portable Devices"))?;
            v.SetUnsignedIntegerValue(&WPD_CLIENT_MINOR_VERSION, 0).map_err(e("Windows Portable Devices"))?;
            v.SetUnsignedIntegerValue(&WPD_CLIENT_REVISION, 0).map_err(e("Windows Portable Devices"))?;
            // SECURITY_IMPERSONATION << 16, as WPD's samples ask; GENERIC_READ: Milan Pro never writes to a device.
            v.SetUnsignedIntegerValue(&WPD_CLIENT_SECURITY_QUALITY_OF_SERVICE, 2 << 16).map_err(e("Windows Portable Devices"))?;
            v.SetUnsignedIntegerValue(&WPD_CLIENT_DESIRED_ACCESS, 0x8000_0000).map_err(e("Windows Portable Devices"))?;
            Ok(v)
        }
    }

    fn open(id: &str) -> Result<IPortableDevice, String> {
        unsafe {
            let d: IPortableDevice = CoCreateInstance(&PortableDeviceFTM, None, CLSCTX_INPROC_SERVER).map_err(e("Windows Portable Devices"))?;
            d.Open(&HSTRING::from(id), &client()?).map_err(e("Cannot open the device"))?;
            Ok(d)
        }
    }

    fn keys(ks: &[PROPERTYKEY]) -> Result<IPortableDeviceKeyCollection, String> {
        unsafe {
            let c: IPortableDeviceKeyCollection =
                CoCreateInstance(&PortableDeviceKeyCollection, None, CLSCTX_INPROC_SERVER).map_err(e("Windows Portable Devices"))?;
            for k in ks {
                c.Add(k).map_err(e("Windows Portable Devices"))?;
            }
            Ok(c)
        }
    }

    /// The children of object `parent`.
    fn children(content: &IPortableDeviceContent, parent: &str) -> Result<Vec<String>, String> {
        unsafe {
            let en = content.EnumObjects(0, &HSTRING::from(parent), None::<&IPortableDeviceValues>).map_err(e("Cannot read the device"))?;
            let mut out = Vec::new();
            loop {
                let mut ids = [PWSTR::null(); 32];
                let mut got = 0u32;
                let hr = en.Next(&mut ids, &mut got);
                for id in ids.iter().take(got as usize) {
                    out.push(take(*id));
                }
                if hr != S_OK || got == 0 {
                    break;
                }
            }
            Ok(out)
        }
    }

    pub(super) fn portable_devices() -> Result<Vec<Device>, String> {
        let _com = Com::init();
        unsafe {
            let m: IPortableDeviceManager =
                CoCreateInstance(&PortableDeviceManager, None, CLSCTX_INPROC_SERVER).map_err(e("Windows Portable Devices is not available"))?;
            let mut n = 0u32;
            m.GetDevices(std::ptr::null_mut(), &mut n).map_err(e("Windows Portable Devices"))?;
            if n == 0 {
                return Ok(Vec::new());
            }
            let mut ids = vec![PWSTR::null(); n as usize];
            m.GetDevices(ids.as_mut_ptr(), &mut n).map_err(e("Windows Portable Devices"))?;
            let ids: Vec<String> = ids.into_iter().take(n as usize).map(|p| take(p)).collect();
            let mut out = Vec::new();
            for id in ids {
                let mut len = 0u32;
                let _ = m.GetDeviceFriendlyName(&HSTRING::from(id.as_str()), PWSTR::null(), &mut len);
                let mut buf = vec![0u16; len.max(1) as usize];
                let name = match m.GetDeviceFriendlyName(&HSTRING::from(id.as_str()), PWSTR(buf.as_mut_ptr()), &mut len) {
                    Ok(()) => String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]),
                    Err(_) => String::new(),
                };
                // A mass-storage device is listed as its drive.
                let protocol = open(&id).ok().and_then(|d| {
                    let props = d.Content().ok()?.Properties().ok()?;
                    let v = props.GetValues(WPD_DEVICE_OBJECT_ID, &keys(&[WPD_DEVICE_PROTOCOL]).ok()?).ok()?;
                    let p = take(v.GetStringValue(&WPD_DEVICE_PROTOCOL).ok()?);
                    let _ = d.Close();
                    Some(p)
                });
                if protocol.as_deref().is_some_and(|p| p.to_ascii_uppercase().starts_with("MSC")) {
                    continue;
                }
                let name = if name.trim().is_empty() { "Portable Device".to_string() } else { name.trim().to_string() };
                out.push(Device { id, name, kind: DeviceKind::Portable });
            }
            Ok(out)
        }
    }

    pub(super) fn portable_files(id: &str, limit: usize) -> Result<(Vec<DeviceFile>, bool), String> {
        let _com = Com::init();
        unsafe {
            let d = open(id)?;
            let content = d.Content().map_err(e("Cannot read the device"))?;
            let props = content.Properties().map_err(e("Cannot read the device"))?;
            let ks = keys(&[WPD_OBJECT_CONTENT_TYPE, WPD_OBJECT_ORIGINAL_FILE_NAME, WPD_OBJECT_NAME, WPD_OBJECT_SIZE])?;
            let (mut out, mut seen) = (Vec::new(), 0usize);
            // WPD_DEVICE_OBJECT_ID: the device's root object.
            let mut stack = vec![("DEVICE".to_string(), String::new(), 0)];
            while let Some((parent, rel, depth)) = stack.pop() {
                let mut subdirs = Vec::new();
                for child in children(&content, &parent)? {
                    seen += 1;
                    if seen > limit {
                        let _ = d.Close();
                        return Ok((out, true));
                    }
                    let Ok(v) = props.GetValues(&HSTRING::from(child.as_str()), &ks) else { continue };
                    let kind = v.GetGuidValue(&WPD_OBJECT_CONTENT_TYPE).unwrap_or_default();
                    let mut name = v.GetStringValue(&WPD_OBJECT_ORIGINAL_FILE_NAME).map(|p| take(p)).unwrap_or_default();
                    if name.is_empty() {
                        name = v.GetStringValue(&WPD_OBJECT_NAME).map(|p| take(p)).unwrap_or_default();
                    }
                    let name = name.replace(['/', '\\'], "_");
                    let here = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
                    if kind == WPD_CONTENT_TYPE_FOLDER || kind == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT {
                        if depth < MAX_DEPTH {
                            subdirs.push((child, here, depth + 1));
                        }
                    } else if is_media(&name) {
                        let size = v.GetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE).unwrap_or(0);
                        out.push(DeviceFile { source: Source::Portable { device: id.to_string(), object: child }, rel: here, size });
                    }
                }
                stack.extend(subdirs.into_iter().rev());
            }
            let _ = d.Close();
            Ok((out, false))
        }
    }

    /// A portable device's file object, read through its default resource (the device is closed when it is dropped).
    pub(super) struct Reader {
        stream: IStream,
        device: IPortableDevice,
        _com: Com,
    }

    impl Drop for Reader {
        fn drop(&mut self) {
            unsafe {
                let _ = self.device.Close();
            }
        }
    }

    impl std::io::Read for Reader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let mut n = 0u32;
            let len = buf.len().min(u32::MAX as usize) as u32;
            let hr = unsafe { self.stream.Read(buf.as_mut_ptr().cast(), len, Some(&mut n)) };
            if hr.is_err() {
                return Err(std::io::Error::other(windows::core::Error::from(hr).message().to_string()));
            }
            Ok(n as usize)
        }
    }

    pub(super) fn reader(device: &str, object: &str) -> Result<Reader, String> {
        let com = Com::init();
        unsafe {
            let d = open(device)?;
            let res = d.Content().and_then(|c| c.Transfer()).map_err(e("Cannot read the device"))?;
            let mut optimal = 0u32;
            let mut stream = None;
            res.GetStream(&HSTRING::from(object), &WPD_RESOURCE_DEFAULT, STGM_READ.0, &mut optimal, &mut stream)
                .map_err(e("Cannot read the file on the device"))?;
            let stream = stream.ok_or_else(|| "Cannot read the file on the device".to_string())?;
            Ok(Reader { stream, device: d, _com: com })
        }
    }
}

pub fn removable_drives() -> Vec<Device> {
    #[cfg(windows)]
    return imp::removable_drives();
    #[cfg(not(windows))]
    Vec::new()
}

pub fn portable_devices() -> Result<Vec<Device>, String> {
    #[cfg(windows)]
    return imp::portable_devices();
    #[cfg(not(windows))]
    Ok(Vec::new())
}

/// The media files of portable device `id` (at most `limit` objects looked at) and whether it stopped short.
pub fn portable_files(id: &str, limit: usize) -> Result<(Vec<DeviceFile>, bool), String> {
    #[cfg(windows)]
    return imp::portable_files(id, limit);
    #[cfg(not(windows))]
    {
        let _ = (id, limit);
        Err("Portable devices need Windows.".into())
    }
}

/// A reader of object `object` on portable device `device`.
pub fn reader(device: &str, object: &str) -> Result<Box<dyn std::io::Read>, String> {
    #[cfg(windows)]
    return Ok(Box::new(imp::reader(device, object)?));
    #[cfg(not(windows))]
    {
        let _ = (device, object);
        Err("Portable devices need Windows.".into())
    }
}
