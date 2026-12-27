fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    // Embeds the icon Explorer, the taskbar and desktop shortcuts show for the exe.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/icon.ico");
        resource.compile().expect("could not embed the icon");
    }
}
