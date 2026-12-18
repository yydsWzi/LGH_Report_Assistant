use std::{fs, path::PathBuf};

pub(crate) fn resolve(configured: &str) -> Result<PathBuf, String> {
    if !configured.is_empty() {
        return Ok(PathBuf::from(configured));
    }
    initialize_default().map_err(|error| {
        format!("无法初始化报表输出目录。请在“工程设置”手动填写或浏览选择。{error}")
    })
}

#[cfg(windows)]
fn initialize_default() -> Result<PathBuf, String> {
    use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;

    let drives = unsafe { GetLogicalDrives() };
    if drives == 0 {
        return Err(format!("无法检测磁盘。{}", std::io::Error::last_os_error()));
    }
    let preferred = (drives & (1 << 3) != 0).then(|| PathBuf::from(r"D:\Report"));
    create_default(preferred, documents_directory)
}

fn create_default(
    preferred: Option<PathBuf>,
    documents: impl FnOnce() -> Result<PathBuf, String>,
) -> Result<PathBuf, String> {
    let path = match preferred {
        Some(path) => path,
        None => documents()?,
    };
    fs::create_dir_all(&path).map_err(|error| format!("{}：{error}", path.display()))?;
    Ok(path)
}

#[cfg(windows)]
fn documents_directory() -> Result<PathBuf, String> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, ptr};
    use windows_sys::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath, KF_FLAG_DONT_VERIFY},
    };

    let mut raw = ptr::null_mut();
    let result = unsafe {
        SHGetKnownFolderPath(
            &FOLDERID_Documents,
            KF_FLAG_DONT_VERIFY as u32,
            ptr::null_mut(),
            &mut raw,
        )
    };
    let path = if result >= 0 && !raw.is_null() {
        let mut len = 0;
        unsafe {
            while *raw.add(len) != 0 {
                len += 1;
            }
            Some(PathBuf::from(OsString::from_wide(
                std::slice::from_raw_parts(raw, len),
            )))
        }
    } else {
        None
    };
    unsafe { CoTaskMemFree(raw.cast()) };
    path.filter(|p| p.is_absolute())
        .ok_or_else(|| format!("无法读取当前用户的文档目录（0x{:08X}）。", result as u32))
}

#[cfg(not(windows))]
fn initialize_default() -> Result<PathBuf, String> {
    let path = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("找不到当前用户的主目录。")?
        .join("Documents");
    create_default(None, || Ok(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_default_or_documents_and_rejects_file_collision() {
        let root = std::env::temp_dir().join(format!(
            "lgh-report-output-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let report = root.join("Report");
        let docs = root.join("Redirected Documents");

        assert_eq!(
            create_default(Some(report.clone()), || panic!("D drive is present")).unwrap(),
            report
        );
        assert!(report.is_dir());
        assert_eq!(create_default(None, || Ok(docs.clone())).unwrap(), docs);
        assert!(docs.is_dir());

        let blocked = root.join("file");
        fs::write(&blocked, b"keep").unwrap();
        assert!(create_default(Some(blocked.clone()), || panic!(
            "Earlier error must be shown"
        ))
        .is_err());
        assert_eq!(fs::read(&blocked).unwrap(), b"keep");
        let custom = root.join("configured");
        assert_eq!(resolve(custom.to_str().unwrap()).unwrap(), custom);
        assert!(!custom.exists());
        fs::remove_dir_all(root).unwrap();
    }
}
