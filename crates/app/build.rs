use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=../../assets/SozAkisi.ico");

    let out_dir = std::env::var("OUT_DIR").unwrap();
    let res_file = Path::new(&out_dir).join("app.res");

    // Try rc.exe from PATH first, then fall back to common MSVC ScopeCppSDK path
    let candidates = [
        "rc.exe",
        r"C:\Program Files\Microsoft Visual Studio\18\Community\SDK\ScopeCppSDK\vc15\SDK\bin\rc.exe",
    ];
    for rc in candidates {
        let status = Command::new(rc)
            .args(["/nologo", "/fo", res_file.to_str().unwrap(), "app.rc"])
            .status();
        if let Ok(s) = status {
            if s.success() {
                println!("cargo:rustc-link-arg-bins={}", res_file.display());
                return;
            }
        }
    }
}
