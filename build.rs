#[path = "vendor/hexa-ui/build/exe.rs"]
mod exe;

// LAME asks the compiler's runtime library which processor it is on. Rust does not link
// that library by itself, and only Intel Macs need it. (Android: platform/android/build.rs.)
fn main() {
    exe::describe("HexaMusic", "HexaMusic music editor");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("TARGET").as_deref() != Ok("x86_64-apple-darwin") {
        return;
    }
    let out = std::process::Command::new("xcrun").args(["clang", "-print-resource-dir"]).output().expect("Apple's command line tools are needed");
    let dir = String::from_utf8_lossy(&out.stdout);
    println!("cargo:rustc-link-arg={}/lib/darwin/libclang_rt.osx.a", dir.trim());
}
