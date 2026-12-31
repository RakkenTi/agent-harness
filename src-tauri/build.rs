// Pack only publisher-supplied, signed files into a production desktop.
// The standalone broker and every rehearsal are deliberately payload-free.
use std::{env, fs, path::PathBuf};
mod companions;

fn main() {
    println!("cargo:rerun-if-changed=../dist");
    println!("cargo:rerun-if-env-changed=HARNESS_DESKTOP_MACHINE_PACKAGE_DIR");
    println!("cargo:rerun-if-env-changed=HARNESS_DESKTOP_MACHINE_POLICY_PUBLIC_KEY");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    companions::embed(&out);
    let dir = env::var_os("HARNESS_DESKTOP_MACHINE_PACKAGE_DIR").map(PathBuf::from);
    if let Some(ref dir) = dir {
        assert!(
            dir.is_absolute() && dir.is_dir(),
            "Use an absolute signed package directory."
        );
        assert!(
            env::var_os("HARNESS_DESKTOP_MACHINE_POLICY_PUBLIC_KEY").is_some(),
            "No machine policy root."
        );
        assert!(
            env::var_os("CARGO_FEATURE_BROKER_PAYLOAD").is_none()
                && env::var_os("CARGO_FEATURE_REHEARSAL").is_none()
                && env::var_os("CARGO_FEATURE_CUSTOM_PROTOCOL").is_some()
                && env::var("PROFILE").as_deref() == Ok("release"),
            "Only the production desktop may embed machine files."
        );
    }
    for (name, limit) in [("machine.msi", 128 * 1024 * 1024), ("machine.json", 16384)] {
        let dest = out.join(name);
        if let Some(ref dir) = dir {
            let path = dir.join(name);
            println!("cargo:rerun-if-changed={}", path.display());
            let metadata = fs::symlink_metadata(&path).expect("Missing signed machine file");
            assert!(
                metadata.is_file() && (1..=limit).contains(&metadata.len()),
                "Unexpected package size."
            );
            fs::copy(path, dest).expect("Stage the signed release components");
        } else {
            fs::write(dest, []).expect("Clear any previous package");
        }
    }
    // Optional, independently checked by the desktop before launching.
    println!("cargo:rerun-if-changed=../vendor/webview2-bootstrapper.bin");
    let setup=PathBuf::from("../vendor/webview2-bootstrapper.bin");
    fs::write(out.join("webview-bootstrapper.bin"),if setup.is_file() { fs::read(setup).unwrap() } else {vec![]}).unwrap();
    tauri_build::build()
}
