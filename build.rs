use std::{env, path::PathBuf, process::Command};

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    println!("cargo:rerun-if-changed=src/macos/Chrome.swift");
    println!("cargo:rerun-if-env-changed=DEVELOPER_DIR");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    let sdk = Command::new("xcrun")
        .args(["--sdk", "macosx", "--show-sdk-path"])
        .output()
        .expect("locate the macOS SDK");
    assert!(sdk.status.success(), "could not locate the macOS SDK");
    let sdk = String::from_utf8(sdk.stdout).expect("SDK path");
    let architecture = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86_64") => "x86_64",
        _ => panic!("unsupported macOS architecture"),
    };
    let status = Command::new("xcrun")
        .args(["--sdk", "macosx", "swiftc", "-sdk", sdk.trim(), "-target"])
        .arg(format!("{architecture}-apple-macos15.0"))
        .args([
            "-O",
            "-parse-as-library",
            "-emit-library",
            "-static",
            "-module-name",
            "BrowsemChrome",
            "src/macos/Chrome.swift",
            "-o",
        ])
        .arg(out.join("libBrowsemChrome.a"))
        .arg("-module-cache-path")
        .arg(out.join("swift-module-cache"))
        .status()
        .expect("compile SwiftUI chrome");
    assert!(status.success(), "SwiftUI chrome failed to compile");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!(
        "cargo:rustc-link-search=native={}/usr/lib/swift",
        sdk.trim()
    );
    let swift = Command::new("xcrun")
        .args(["--find", "swiftc"])
        .output()
        .expect("locate the Swift toolchain");
    assert!(
        swift.status.success(),
        "could not locate the Swift toolchain"
    );
    let swift = String::from_utf8(swift.stdout).expect("Swift compiler path");
    let toolchain = PathBuf::from(swift.trim());
    if let Some(usr) = toolchain.parent().and_then(|bin| bin.parent()) {
        println!(
            "cargo:rustc-link-search=native={}",
            usr.join("lib/swift/macosx").display()
        );
    }
    println!("cargo:rustc-link-lib=static=BrowsemChrome");
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}
