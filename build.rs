use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/rustviewer.rc");
    println!("cargo:rerun-if-changed=assets/icon_64.rgba");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let res_obj = out_dir.join("rustviewer_res.o");

    // Compile the .rc (icon + version info) into a COFF object with windres (LLVM-MinGW).
    for tool in ["x86_64-w64-mingw32-windres", "windres"] {
        let status = Command::new(tool)
            .args([
                "-i",
                "assets/rustviewer.rc",
                "-I",
                "assets",
                "-o",
                res_obj.to_str().unwrap(),
                "-O",
                "coff",
            ])
            .status();
        if let Ok(s) = status {
            if s.success() {
                println!("cargo:rustc-link-arg-bins={}", res_obj.display());
                return;
            }
        }
    }
    println!("cargo:warning=windres not found on PATH; exe Explorer icon was not embedded");
}
