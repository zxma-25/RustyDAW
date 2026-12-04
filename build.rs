fn main() {
    println!("cargo:rerun-if-changed=images/oxide-app.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resources = winres::WindowsResource::new();
        resources.set_icon("images/oxide-app.ico");
        resources
            .compile()
            .expect("failed to embed the Windows application icon");
    }
}
