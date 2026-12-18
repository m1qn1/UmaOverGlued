//! Windows: puts the icon and version information into the executable.

fn main() {
    println!("cargo:rerun-if-changed=../../packaging/icon.ico");
    println!("cargo:rerun-if-env-changed=UOG_BUILD");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../../packaging/icon.ico")
        .set("ProductName", "UmaOverGlued")
        .set("FileDescription", "UmaOverGlued")
        .set("OriginalFilename", "UmaOverGlued.exe");
    // A missing resource compiler only costs the icon.
    if let Err(e) = res.compile() {
        println!("cargo:warning=no icon in the executable: {e}");
    }
}
