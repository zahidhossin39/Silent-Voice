#[cfg(windows)]
pub fn copy_audio_file(path: &std::path::Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    // GlobalFree lives in Foundation, not System::Memory, in windows 0.58.
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW,
        SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::UI::Shell::{DROPFILES, FD_FILESIZE, FILEDESCRIPTORW, FILEGROUPDESCRIPTORW};
    use windows::core::w;

    let wide_path: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .chain(std::iter::once(0))
        .collect();

    let dropfiles = DROPFILES {
        pFiles: std::mem::size_of::<DROPFILES>() as u32,
        pt: windows::Win32::Foundation::POINT { x: 0, y: 0 },
        fNC: windows::Win32::Foundation::BOOL(0),
        fWide: windows::Win32::Foundation::BOOL(1),
    };

    let total_size = std::mem::size_of::<DROPFILES>() + (wide_path.len() * 2);

    // Read the file first: a missing or unreadable file fails before any
    // global memory exists (those early returns used to leak the blocks).
    let file_len = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    let file_bytes = std::fs::read(path).map_err(|e| e.to_string())?;

    /// Global memory blocks this function still owns; Drop frees them, so
    /// every early return releases what it allocated. A block the clipboard
    /// accepted is taken out (the clipboard owns it then).
    struct Blocks(Vec<windows::Win32::Foundation::HGLOBAL>);
    impl Drop for Blocks {
        fn drop(&mut self) {
            for h in self.0.drain(..) {
                unsafe {
                    let _ = GlobalFree(h);
                }
            }
        }
    }
    /// Allocate `size` bytes, fill them with `fill`, and keep the block in `owned`.
    unsafe fn block(
        owned: &mut Blocks,
        size: usize,
        fill: impl FnOnce(*mut u8),
    ) -> Result<windows::Win32::Foundation::HGLOBAL, String> {
        let h = GlobalAlloc(GMEM_MOVEABLE, size).map_err(|e| e.to_string())?;
        owned.0.push(h);
        let ptr = GlobalLock(h);
        if ptr.is_null() {
            return Err("Failed to lock global memory".into());
        }
        fill(ptr as *mut u8);
        let _ = GlobalUnlock(h);
        Ok(h)
    }

    unsafe {
        let mut owned = Blocks(Vec::new());

        // --- CF_HDROP ---
        let h_drop = block(&mut owned, total_size, |ptr| {
            std::ptr::copy_nonoverlapping(
                &dropfiles as *const DROPFILES as *const u8,
                ptr,
                std::mem::size_of::<DROPFILES>(),
            );
            std::ptr::copy_nonoverlapping(
                wide_path.as_ptr() as *const u8,
                ptr.add(std::mem::size_of::<DROPFILES>()),
                wide_path.len() * 2,
            );
        })?;

        // --- CFSTR_FILEDESCRIPTORW ---
        let file_name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .encode_wide()
            .collect::<Vec<u16>>();
        let mut fd = FILEDESCRIPTORW::default();
        fd.dwFlags = FD_FILESIZE.0 as u32;
        fd.nFileSizeLow = file_len as u32;
        fd.nFileSizeHigh = (file_len >> 32) as u32;
        let name_copy_len = file_name.len().min(259);
        for i in 0..name_copy_len {
            fd.cFileName[i] = file_name[i]; // packed struct: no slice borrows
        }
        // cFileName is already zero-init from Default, so null terminator is in place.
        let h_fgd = block(&mut owned, std::mem::size_of::<FILEGROUPDESCRIPTORW>(), |ptr| {
            let fgd = &mut *(ptr as *mut FILEGROUPDESCRIPTORW);
            fgd.cItems = 1;
            fgd.fgd[0] = fd;
        })?;

        // --- CFSTR_FILECONTENTS (raw bytes) ---
        // Electron/Chromium apps (e.g. WhatsApp Desktop) ignore CF_HDROP and only
        // read the FileGroupDescriptorW + FileContents virtual-file pair.
        let h_contents = block(&mut owned, file_bytes.len(), |ptr| {
            std::ptr::copy_nonoverlapping(file_bytes.as_ptr(), ptr, file_bytes.len());
        })?;

        // --- CF_UNICODETEXT (file path as fallback) ---
        let path_wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let text_size = path_wide.len() * 2;
        let h_text = block(&mut owned, text_size, |ptr| {
            std::ptr::copy_nonoverlapping(path_wide.as_ptr() as *const u8, ptr, text_size);
        })?;

        // --- Register custom clipboard format IDs ---
        let cf_descriptor = RegisterClipboardFormatW(w!("FileGroupDescriptorW"));
        let cf_contents = RegisterClipboardFormatW(w!("FileContents"));

        // --- Single clipboard session: set all formats ---
        let mut hdrop_ok = false;
        if OpenClipboard(HWND::default()).is_ok() {
            if EmptyClipboard().is_ok() {
                for (format, handle) in [
                    (15u32, h_drop),
                    (cf_descriptor, h_fgd),
                    (cf_contents, h_contents),
                    (13u32, h_text),
                ] {
                    if SetClipboardData(format, HANDLE(handle.0)).is_ok() {
                        owned.0.retain(|h| h.0 != handle.0);
                        if format == 15 {
                            hdrop_ok = true;
                        }
                    }
                }
            }
            let _ = CloseClipboard();
        }
        drop(owned); // frees whatever the clipboard did not accept

        if hdrop_ok {
            Ok(())
        } else {
            Err("Failed to set clipboard data".into())
        }
    }
}

#[cfg(not(windows))]
pub fn copy_audio_file(_path: &std::path::Path) -> Result<(), String> {
    Err("Audio file copying is only supported on Windows".into())
}
