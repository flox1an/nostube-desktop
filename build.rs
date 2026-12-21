fn main() {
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
