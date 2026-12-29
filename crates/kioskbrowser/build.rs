fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon_with_id("../../assets/icon.ico", "1");
        resource
            .set("FileDescription", "Kiosk Browser")
            .set("ProductName", "Kiosk Browser")
            .set("CompanyName", env!("CARGO_PKG_AUTHORS"));
        if let Err(error) = resource.compile() {
            println!("cargo:warning=no icon in the program: {error}");
        }
    }
}
