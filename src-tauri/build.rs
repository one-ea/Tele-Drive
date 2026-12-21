fn main() {
    // The desktop shell links the shared service library with the optional
    // WinFsp mount adapter. Delay-load the system WinFsp DLL so the app can
    // start even when the driver is not installed.
    #[cfg(all(windows, target_arch = "x86_64"))]
    winfsp::build::winfsp_link_delayload();
    tauri_build::build()
}
