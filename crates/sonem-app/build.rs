//! Puts the icon and version details into SonemApp.exe (Explorer, taskbar, shortcuts).
//! Calls windres itself, inside the output folder with relative names, because
//! windres breaks on folders with spaces in their name.
use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=../../assets/sonem.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("gnu") || Command::new("windres").arg("--version").output().is_err() {
        println!("cargo:warning=built without the program icon: that needs the GNU toolchain and windres");
        return;
    }
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let v = env::var("CARGO_PKG_VERSION").unwrap();
    let nums = format!("{},0", v.replace('.', ","));
    fs::copy("../../assets/sonem.ico", out.join("sonem.ico")).expect("assets/sonem.ico");
    fs::write(
        out.join("app.rc"),
        format!(
            r#"1 ICON "sonem.ico"
1 VERSIONINFO
FILEVERSION {nums}
PRODUCTVERSION {nums}
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "ProductName", "Sonem"
      VALUE "FileDescription", "Sonem"
      VALUE "FileVersion", "{v}"
      VALUE "ProductVersion", "{v}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
        ),
    )
    .unwrap();
    let ok = Command::new("windres").args(["app.rc", "-O", "coff", "-o", "app.o"]).current_dir(&out).status().expect("windres (part of MinGW) is needed to build");
    assert!(ok.success(), "windres could not add the icon");
    println!("cargo:rustc-link-arg-bins={}", out.join("app.o").display());
}
