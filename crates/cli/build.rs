fn main() {
    // clap's debug command parser grows with the command inventory. Reserve
    // enough main-thread stack for parsing on MSVC.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bin=tele-drive=/STACK:8388608");
    }
    #[cfg(all(windows, target_arch = "x86_64", feature = "mount"))]
    winfsp::build::winfsp_link_delayload();
}
