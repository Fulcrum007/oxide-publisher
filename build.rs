fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=assets/oxide-icon.ico");
    let mut resource = winres::WindowsResource::new();
    resource.set_icon("assets/oxide-icon.ico");
    resource.set("ProductName", "Oxide Studio Publisher");
    resource.set("FileDescription", "Oxide Studio Publisher");
    resource.set("CompanyName", "Oxide Studio");
    resource.set("LegalCopyright", "Copyright (C) 2026 Dan Borja");
    resource.set("FileVersion", env!("CARGO_PKG_VERSION"));
    resource.set("ProductVersion", env!("CARGO_PKG_VERSION"));
    resource
        .compile()
        .expect("embed the Oxide Studio Publisher application icon");
}
