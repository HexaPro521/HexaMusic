//! LAME asks the compiler's runtime library which processor it is on. Rust does not
//! link that library by itself, and only Intel-type ones need it.
fn main() {
    println!("cargo:rerun-if-env-changed=ANDROID_NDK_HOME");
    let target = std::env::var("TARGET").unwrap_or_default();
    let arch = match target.as_str() {
        "x86_64-linux-android" => "x86_64",
        "i686-linux-android" => "i686",
        _ => return,
    };
    let ndk = std::env::var("ANDROID_NDK_HOME").expect("ANDROID_NDK_HOME is not set");
    let host = if cfg!(windows) { "windows-x86_64" } else if cfg!(target_os = "macos") { "darwin-x86_64" } else { "linux-x86_64" };
    let clang = std::path::Path::new(&ndk).join("toolchains/llvm/prebuilt").join(host).join("lib/clang");
    let lib = std::fs::read_dir(&clang).into_iter().flatten().flatten().map(|d| d.path().join(format!("lib/linux/libclang_rt.builtins-{arch}-android.a"))).find(|p| p.exists());
    println!("cargo:rustc-link-arg={}", lib.expect("the NDK has no runtime library for Intel processors").display());
}
