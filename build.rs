fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/nostube.rc");
        println!("cargo:rerun-if-changed=assets/nostube.ico");
        embed_resource::compile_for("assets/nostube.rc", ["nostube"], embed_resource::NONE)
            .manifest_required()
            .expect("failed to embed the NosTube icon");
    }

    if pkg_config::Config::new().probe("mpv").is_ok() {
        return;
    }

    // Fallback for Homebrew on Apple Silicon / Intel macOS
    for path in ["/opt/homebrew/lib", "/usr/local/lib"] {
        if std::path::Path::new(path).join("libmpv.dylib").exists() {
            println!("cargo:rustc-link-search=native={path}");
            println!("cargo:rustc-link-lib=dylib=mpv");
            return;
        }
    }

    println!("cargo:rustc-link-lib=dylib=mpv");
}
