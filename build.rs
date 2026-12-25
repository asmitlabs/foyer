use std::path::Path;

fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/foyer.ico");
        res.set("ProductName", "Foyer");
        res.set("CompanyName", "Asmit Labs");
        res.set("FileDescription", "Foyer by Asmit Labs");
        res.compile().expect("failed to embed Windows resources");
    }

    // libmpv is embedded into the exe when CI (or tools/fetch-libmpv.ps1) has put the gzip-compressed DLL and its
    // SHA-256 into vendor/. Without them the app still builds and looks for libmpv-2.dll at run time instead.
    println!("cargo:rustc-check-cfg=cfg(has_libmpv)");
    println!("cargo:rerun-if-changed=vendor/libmpv-2.dll.gz");
    println!("cargo:rerun-if-changed=vendor/libmpv-2.dll.sha256");
    println!("cargo:rerun-if-changed=build.rs");
    let dir = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into())).join("vendor");
    let gz = dir.join("libmpv-2.dll.gz");
    let sha = dir.join("libmpv-2.dll.sha256");
    let hash = std::fs::read_to_string(&sha).map(|s| s.trim().to_lowercase()).unwrap_or_default();
    if gz.exists() && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        println!("cargo:rustc-cfg=has_libmpv");
        println!("cargo:rustc-env=FOYER_LIBMPV_GZ={}", gz.display());
        println!("cargo:rustc-env=FOYER_LIBMPV_SHA256={}", hash);
    } else {
        println!("cargo:warning=vendor/libmpv-2.dll.gz not found: building without the embedded player library");
        println!("cargo:rustc-env=FOYER_LIBMPV_SHA256=");
    }
}
