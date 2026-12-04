//! The Windows program's icon and version, in its resources.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-env-changed=UAHAM_BRIDGE_RELEASE");
    #[cfg(windows)]
    {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/icon.ico");
        resource.set("ProductName", "UaHam Bridge");
        resource.set("FileDescription", "UaHam Bridge");
        resource.set("LegalCopyright", "© 2026 Petro Ostapuk, MIT");
        if let Err(e) = resource.compile() {
            println!("cargo:warning=no Windows resources: {e}");
        }
    }
}
