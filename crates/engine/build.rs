//! Links the engine archive that scripts/engine.sh built from engine.lock.

use std::{env, path::PathBuf};

fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets it")).join("../..");
    let lock = root.join("engine.lock");
    println!("cargo:rerun-if-changed={}", lock.display());
    println!("cargo:rerun-if-env-changed=XTTY_ENGINE_DIR");

    let dir = match env::var_os("XTTY_ENGINE_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => {
            let revision = std::fs::read_to_string(&lock).expect("engine.lock is readable");
            let suffix = if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
                let arch = env::var("CARGO_CFG_TARGET_ARCH").expect("cargo sets the target architecture");
                format!("-native-linux-{arch}-baseline")
            } else {
                String::new()
            };
            root.join(".work/engine").join(format!("{}{suffix}", revision.trim()))
        }
    };
    let archive = dir.join("lib/libghostty-engine.a");
    println!("cargo:rerun-if-changed={}", archive.display());
    assert!(
        archive.is_file(),
        "{} is missing: run `make engine`",
        archive.display()
    );
    println!("cargo:rustc-env=ENGINE_TERMINFO={}", dir.join("share/ghostty.terminfo").display());
    println!("cargo:rustc-link-search=native={}", dir.join("lib").display());
    println!("cargo:rustc-link-lib=static=ghostty-engine");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let prefix = dir.join("share/shadertoy_prefix.glsl");
        println!("cargo:rerun-if-changed={}", prefix.display());
        println!("cargo:rustc-env=ENGINE_SHADER_PREFIX={}", prefix.display());
        for framework in ["AudioToolbox", "Carbon", "CoreAudio", "CoreFoundation", "CoreGraphics", "CoreText", "CoreVideo", "Foundation", "IOSurface", "Metal", "QuartzCore"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        println!("cargo:rustc-link-lib=dylib=objc");
    }
}
