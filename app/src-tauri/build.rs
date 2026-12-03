fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        use std::{path::PathBuf, process::Command};
        let output = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        let architecture = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
            Ok("aarch64") => "arm64",
            Ok("x86_64") => "x86_64",
            _ => panic!("Unsupported macOS architecture"),
        };
        let optimization = format!(
            "-O{}",
            std::env::var("OPT_LEVEL").unwrap_or_else(|_| "0".into())
        );
        let mut objects = Vec::new();
        for bridge in ["voice", "icon", "desktop", "audio", "window", "hud", "color"] {
            let source = format!("native/{bridge}.m");
            let object = output.join(format!("{bridge}.o"));
            let compiled = Command::new("xcrun")
                .args([
                    "--sdk",
                    "macosx",
                    "clang",
                    "-arch",
                    architecture,
                    "-mmacosx-version-min=13.0",
                    "-fobjc-arc",
                    "-Wall",
                    "-Wextra",
                    &optimization,
                    "-c",
                    &source,
                    "-o",
                ])
                .arg(&object)
                .status()
                .expect("launch Apple clang");
            assert!(compiled.success(), "compile the macOS {bridge} bridge");
            println!("cargo:rerun-if-changed={source}");
            objects.push(object);
        }
        let archived = Command::new("xcrun")
            .args(["ar", "crs"])
            .arg(output.join("libaccio_native.a"))
            .args(&objects)
            .status()
            .expect("launch Apple ar");
        assert!(archived.success(), "archive the macOS bridges");
        println!("cargo:rustc-link-search=native={}", output.display());
        println!("cargo:rustc-link-lib=static=accio_native");
        for framework in [
            "AppKit", "ApplicationServices", "AudioToolbox", "AVFoundation", "CoreAudio", "Speech", "Foundation",
            "NaturalLanguage", "QuartzCore",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
    tauri_build::build();
}
