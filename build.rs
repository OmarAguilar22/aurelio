fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default() == "windows" {
        if std::path::Path::new("aurelio.ico").exists() {
            let mut res = winres::WindowsResource::new();
            res.set_icon("aurelio.ico");
            let _ = res.compile();
        }
    }
}
