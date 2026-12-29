use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/app_icon.ico");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    if target_os == "windows" && target_env == "gnu" {
        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR unset"));
        let res_obj = out_dir.join("app_res.o");
        let status = Command::new("x86_64-w64-mingw32-windres")
            .args(["assets/app.rc", "-O", "coff", "-o"])
            .arg(&res_obj)
            .status();

        match status {
            Ok(s) if s.success() => {
                println!("cargo:rustc-link-arg={}", res_obj.display());
            }
            Ok(s) => {
                println!("cargo:warning=windres exited with status {s}; continuing without icon");
            }
            Err(e) => {
                println!("cargo:warning=windres not available ({e}); continuing without icon");
            }
        }
    }
}
