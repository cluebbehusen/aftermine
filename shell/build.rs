//! Capture provenance in the native executable, and give the Windows program
//! its icon.
#[path = "../build-support/identity.rs"]
mod identity;

const WINDOWS_ICON: &str = "../assets/icon/aftermine.ico";

fn main() {
    identity::configure("shell");
    println!("cargo:rerun-if-changed={WINDOWS_ICON}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon(WINDOWS_ICON)
            // Explorer shows these in the file's properties; the crate's own
            // description is written for developers.
            .set("FileDescription", "Aftermine")
            .set("ProductName", "Aftermine")
            .compile()
            .expect("embedding the Windows program icon");
    }
}
