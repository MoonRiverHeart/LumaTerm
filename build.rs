fn main() {
    println!("cargo:rerun-if-changed=desktop/icons/LumaTerm.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set("FileDescription", "LumaTerm")
            .set("ProductName", "LumaTerm")
            .set_icon("desktop/icons/LumaTerm.ico")
            .compile()
            .expect("could not embed the LumaTerm icon");
    }
}
