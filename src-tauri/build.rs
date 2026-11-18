fn main() {
  // Must run before tauri_build, which validates the bundle inputs it is
  // configured with (tauri.macos.conf.json lists the framework built here).
  // Build scripts compile for the host, so the module itself is host-gated;
  // only a macOS host can produce (and only a macOS target needs) the adapter.
  #[cfg(target_os = "macos")]
  if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
    mediaremote_adapter::build();
  }
  tauri_build::build()
}

/// Builds the vendored `mediaremote-adapter` (see vendor/mediaremote-adapter/
/// VENDORED.md) into `gen/mediaremote/MediaRemoteAdapter.framework`: universal
/// (arm64 + x86_64), macOS 13+, ad-hoc signed. It is never linked into the app;
/// the macOS media backend hands it to the system `/usr/bin/perl` at runtime.
/// Our own per-source watcher (`macos/media_sources.m`, run by
/// `macos/media-sources.pl`) is compiled into the same framework.
#[cfg(target_os = "macos")]
mod mediaremote_adapter {
  use std::fs;
  use std::path::{Path, PathBuf};
  use std::process::Command;

  const NAME: &str = "MediaRemoteAdapter";
  const SOURCES: &[&str] = &[
    "src/adapter/env.m",
    "src/adapter/get.m",
    "src/adapter/globals.m",
    "src/adapter/keys.m",
    "src/adapter/now_playing.m",
    "src/adapter/repeat.m",
    "src/adapter/seek.m",
    "src/adapter/send.m",
    "src/adapter/shuffle.m",
    "src/adapter/speed.m",
    "src/adapter/stream.m",
    "src/adapter/test.m",
    "src/private/MediaRemote.m",
    "src/utility/Debounce.m",
    "src/utility/helpers.m",
  ];
  /// Mutsumi's own sources, relative to the crate root (not upstream code).
  const OWN_SOURCES: &[&str] = &["macos/media_sources.m"];

  const INFO_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>MediaRemoteAdapter</string>
  <key>CFBundleIdentifier</key><string>io.github.yanhanruan.mutsumi.MediaRemoteAdapter</string>
  <key>CFBundleName</key><string>MediaRemoteAdapter</string>
  <key>CFBundlePackageType</key><string>FMWK</string>
  <key>CFBundleShortVersionString</key><string>0.1</string>
  <key>CFBundleVersion</key><string>0.1.0</string>
</dict>
</plist>
"#;

  pub fn build() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let vendor = manifest.join("vendor/mediaremote-adapter");
    let own_sources: Vec<PathBuf> = OWN_SOURCES.iter().map(|source| manifest.join(source)).collect();
    let out_dir = manifest.join("gen/mediaremote");
    let framework = out_dir.join(format!("{NAME}.framework"));
    let binary_rel = format!("{NAME}.framework/Versions/A/{NAME}");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", vendor.display());
    for source in &own_sources {
      println!("cargo:rerun-if-changed={}", source.display());
    }
    // A missing output always reruns the script, so deleting gen/ rebuilds it.
    println!("cargo:rerun-if-changed={}", out_dir.join(&binary_rel).display());
    println!("cargo:rustc-env=MUTSUMI_MEDIAREMOTE_BUILD_DIR={}", out_dir.display());

    // Build into a per-process scratch directory and swap it in, so a
    // concurrent build (rust-analyzer, a second target dir) never observes a
    // half-written framework. Our own scratch dir is removed on any failure.
    let staging = out_dir.join(format!(".{NAME}.{}.tmp", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    let staged = staging.join(format!("{NAME}.framework"));
    let result = build_into(&vendor, &own_sources, &staged, &binary_rel).and_then(|()| {
      let _ = fs::remove_dir_all(&framework);
      match fs::rename(&staged, &framework) {
        Ok(()) => Ok(()),
        // Another build installed a framework between our remove and rename.
        Err(_) if out_dir.join(&binary_rel).is_file() => Ok(()),
        Err(e) => Err(format!("install MediaRemoteAdapter.framework: {e}")),
      }
    });
    let _ = fs::remove_dir_all(&staging);
    if let Err(e) = result {
      panic!("{e}");
    }
  }

  fn build_into(vendor: &Path, own_sources: &[PathBuf], staged: &Path, binary_rel: &str) -> Result<(), String> {
    let versioned = staged.join("Versions/A");
    fs::create_dir_all(versioned.join("Resources")).map_err(|e| format!("create framework layout: {e}"))?;

    let mut clang = Command::new("xcrun");
    clang
      .current_dir(vendor)
      .args(["clang", "-arch", "arm64", "-arch", "x86_64", "-mmacosx-version-min=13.0"])
      .args(["-dynamiclib", "-fobjc-arc", "-fvisibility=default", "-O2", "-Iinclude", "-Isrc"])
      .args(SOURCES)
      .args(own_sources)
      .args(["-framework", "Foundation", "-framework", "AppKit", "-framework", "UniformTypeIdentifiers"])
      .arg("-install_name")
      .arg(format!("@rpath/{binary_rel}"))
      .arg("-o")
      .arg(versioned.join(NAME));
    run(&mut clang, "compile MediaRemoteAdapter.framework")?;

    fs::write(versioned.join("Resources/Info.plist"), INFO_PLIST).map_err(|e| format!("write Info.plist: {e}"))?;
    symlink("A", &staged.join("Versions/Current"))?;
    symlink(&format!("Versions/Current/{NAME}"), &staged.join(NAME))?;
    symlink("Versions/Current/Resources", &staged.join("Resources"))?;

    run(
      Command::new("codesign").args(["--force", "--sign", "-"]).arg(staged),
      "ad-hoc sign MediaRemoteAdapter.framework",
    )
  }

  fn symlink(target: &str, link: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(target, link).map_err(|e| format!("create framework symlink {}: {e}", link.display()))
  }

  fn run(command: &mut Command, what: &str) -> Result<(), String> {
    let status = command.status().map_err(|e| format!("failed to {what}: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("failed to {what}: {status}")) }
  }
}
