//! 文件操作：对话框选择 / 属性页 / 打开所在位置（P2-4 自 main.rs 拆出）

/// 系统文件选择对话框。取消或非 Windows 平台返回 None。
#[cfg(windows)]
pub fn browse_file_dialog(title: &str, filter: &str) -> Option<String> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let filter_w: Vec<u16> = filter.encode_utf16().chain(std::iter::once(0)).collect();
    // P3-04：Windows 长路径上限 32767 个 UTF-16，1024 会截断超长路径导致对话框失败
    let mut file_buf = vec![0u16; 32768];
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: HWND::default(),
        lpstrFilter: PCWSTR(filter_w.as_ptr()),
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: PCWSTR(title_w.as_ptr()),
        Flags: OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_EXPLORER,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut ofn).as_bool() } {
        let len = file_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(file_buf.len());
        let path = String::from_utf16_lossy(&file_buf[..len]);
        if path.is_empty() {
            None
        } else {
            Some(path)
        }
    } else {
        None
    }
}

#[cfg(not(windows))]
pub fn browse_file_dialog(_title: &str, _filter: &str) -> Option<String> {
    None
}

/// 系统保存文件对话框。取消或非 Windows 平台返回 None。
#[cfg(windows)]
pub fn save_file_dialog(title: &str, filter: &str) -> Option<String> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Controls::Dialogs::{
        GetSaveFileNameW, OFN_EXPLORER, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let filter_w: Vec<u16> = filter.encode_utf16().chain(std::iter::once(0)).collect();
    let mut file_buf = vec![0u16; 32768];
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: HWND::default(),
        lpstrFilter: PCWSTR(filter_w.as_ptr()),
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: PCWSTR(title_w.as_ptr()),
        Flags: OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT | OFN_EXPLORER,
        ..Default::default()
    };
    if unsafe { GetSaveFileNameW(&mut ofn).as_bool() } {
        let len = file_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(file_buf.len());
        let path = String::from_utf16_lossy(&file_buf[..len]);
        if path.is_empty() {
            None
        } else {
            Some(path)
        }
    } else {
        None
    }
}

#[cfg(not(windows))]
pub fn save_file_dialog(_title: &str, _filter: &str) -> Option<String> {
    None
}

/// 显示文件属性页（ShellExecuteExW "properties" verb）。
#[cfg(windows)]
pub fn show_properties(path: &str) {
    use std::mem;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW};
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOW;

    if path.trim().is_empty() {
        log::warn!("Properties: empty target");
        return;
    }

    let verb = "properties\0";
    let verb_wide: Vec<u16> = verb.encode_utf16().collect();
    let file_wide: Vec<u16> = std::ffi::OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut sei: SHELLEXECUTEINFOW = unsafe { mem::zeroed() };
    sei.cbSize = mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_INVOKEIDLIST;
    sei.lpVerb = PCWSTR(verb_wide.as_ptr());
    sei.lpFile = PCWSTR(file_wide.as_ptr());
    sei.nShow = SW_SHOW.0;

    let success = unsafe { ShellExecuteExW(&mut sei) };
    if success.is_err() {
        log::error!("Failed to show properties for: {}", path);
    }
}

#[cfg(not(windows))]
pub fn show_properties(_path: &str) {
    log::warn!("Properties dialog is only supported on Windows");
}

/// 打开文件所在位置并选中：后台线程经 SHOpenFolderAndSelectItems 让 shell 复用同目录已开窗口，
/// 不再每次拉起新的 explorer.exe 进程。
#[cfg(windows)]
pub fn open_file_location(path: &str) {
    let path = path.to_string();
    let spawn = std::thread::Builder::new()
        .name("open-file-location".to_string())
        .spawn(move || open_file_location_blocking(&path));
    if let Err(err) = spawn {
        log::error!("Failed to spawn open-file-location thread: {}", err);
    }
}

#[cfg(windows)]
fn open_file_location_blocking(path: &str) {
    use windows::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };

    if crate::runner::is_url(path) {
        log::debug!("Skip open file location for URL target: {}", path);
        return;
    }

    // SHOpenFolderAndSelectItems 会加载 shell 扩展，需要 OLE/STA 公寓；新线程先初始化 COM，
    // 成功后配对反初始化（失败时跳过，避免破坏其他线程的 COM 状态）。
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let initialized = com.is_ok();
    if !initialized {
        log::warn!("open-file-location: CoInitializeEx failed: {:?}", com);
    }

    if !reveal_path_via_shell(path) {
        // 目标本身无法解析（不存在的叶子或虚拟命名空间）：退回打开父目录，保留旧兜底语义。
        let folder = std::path::Path::new(path)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.to_string_lossy().into_owned());
        if !folder.is_some_and(|folder| reveal_path_via_shell(&folder)) {
            log::error!(
                "Failed to open file location for {}: shell could not reveal the path",
                path
            );
        }
    }

    if initialized {
        // SAFETY: 与上面的成功初始化配对。
        unsafe { CoUninitialize() };
    }
}

/// 让 shell 打开 `path` 所在目录并选中它（若本身是目录则直接打开）。返回是否成功。
/// PIDL 为二进制结构，空格/中文/逗号/引号/UNC 路径天然无需转义。
#[cfg(windows)]
fn reveal_path_via_shell(path: &str) -> bool {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::{ILFree, SHOpenFolderAndSelectItems, SHParseDisplayName};
    use windows::core::PCWSTR;

    let path_wide: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut pidl = std::ptr::null_mut();
    // SAFETY: path_wide 以 NUL 结尾；PIDL 在调用后释放。
    let parsed = unsafe { SHParseDisplayName(PCWSTR(path_wide.as_ptr()), None, &raw mut pidl, 0, None) };
    if parsed.is_err() || pidl.is_null() {
        return false;
    }
    // SAFETY: pidl 由 SHParseDisplayName 分配，调用后立即释放；shell 复用同目录已开窗口并选中该项。
    let status = unsafe { SHOpenFolderAndSelectItems(pidl.cast_const(), None, 0) };
    // SAFETY: pidl 已不再使用。
    unsafe { ILFree(Some(pidl.cast_const())) };
    match status {
        Ok(()) => {
            log::info!("Opened file location: {}", path);
            true
        }
        Err(err) => {
            // 调用方可能仍能打开父目录；此处仅记 debug，避免已兜底成功却报错。
            log::debug!("SHOpenFolderAndSelectItems failed for {}: {}", path, err);
            false
        }
    }
}

#[cfg(not(windows))]
pub fn open_file_location(path: &str) {
    log::warn!(
        "Open file location not supported on non-Windows platform: {}",
        path
    );
}
