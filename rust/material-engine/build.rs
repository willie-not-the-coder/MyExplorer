use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let repository_root = manifest_dir.join("../..");
    let icon = repository_root.join("res").join("MyExplorer.ico");
    let manifest = repository_root.join("res").join("MyExplorer.manifest");

    println!("cargo:rerun-if-changed={}", icon.display());
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rerun-if-env-changed=CARGO_CFG_TARGET_OS");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    println!("cargo:warning=MyExplorer resource build script active; target={target_os}");
    if target_os != "windows" {
        return;
    }

    if !icon.is_file() {
        panic!("MyExplorer application icon is missing: {}", icon.display());
    }
    if !manifest.is_file() {
        panic!("MyExplorer application manifest is missing: {}", manifest.display());
    }
    let icon_bytes = std::fs::read(&icon).expect("failed to read MyExplorer.ico");
    if icon_bytes.len() < 6
        || icon_bytes[0] != 0
        || icon_bytes[1] != 0
        || icon_bytes[2] != 1
        || icon_bytes[3] != 0
    {
        panic!("MyExplorer.ico is not a valid Windows icon file");
    }
    let icon_count = u16::from_le_bytes([icon_bytes[4], icon_bytes[5]]) as usize;
    let directory_end = 6usize.saturating_add(icon_count.saturating_mul(16));
    if icon_count < 1 || directory_end > icon_bytes.len() {
        panic!("MyExplorer.ico has an invalid image directory");
    }
    for index in 0..icon_count {
        let entry = 6 + index * 16;
        let size = u32::from_le_bytes(icon_bytes[entry + 8..entry + 12].try_into().expect("ICO entry size")) as usize;
        let offset = u32::from_le_bytes(icon_bytes[entry + 12..entry + 16].try_into().expect("ICO entry offset")) as usize;
        if size == 0 || offset < directory_end || offset.checked_add(size).filter(|end| *end <= icon_bytes.len()).is_none() {
            panic!("MyExplorer.ico contains an invalid image payload at entry {index}");
        }
    }
    println!("cargo:warning=Validated MyExplorer.ico directory: {icon_count} image sizes");

    // The egui window icon only affects the live window. This resource adds
    // RT_GROUP_ICON/RT_ICON to the PE executable so Explorer, taskbar pins,
    // shortcuts and installer-created thumbnails resolve the actual icon.
    let icon_path = icon.to_string_lossy();
    let manifest_path = manifest.to_string_lossy();
    let mut resource = winres::WindowsResource::new();
    resource
        .set_icon(icon_path.as_ref())
        .set_manifest_file(manifest_path.as_ref())
        .set("FileDescription", "MyExplorer")
        .set("ProductName", "MyExplorer")
        .set("InternalName", "MyExplorer")
        .set("OriginalFilename", "MyExplorer-portable.exe");
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "gnu" {
        let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
        let resource_file = out_dir.join("resource.rc");
        let resource_object = out_dir.join("resource.o");
        resource
            .write_resource_file(&resource_file)
            .expect("failed to write Windows resource file");

        let windres = if cfg!(windows) { "windres.exe" } else { "windres" };
        let status = Command::new(windres)
            .arg(format!("-I{}", manifest_dir.display()))
            .arg(&resource_file)
            .arg(&resource_object)
            .status()
            .expect("failed to run windres");
        if !status.success() {
            panic!("windres failed to compile MyExplorer Windows resources");
        }
        println!(
            "cargo:rustc-link-arg-bin=MyExplorer-portable={}",
            resource_object.display()
        );
    } else {
        resource
            .compile()
            .expect("failed to embed MyExplorer.ico and manifest into the Windows executable");
    }
    println!("cargo:warning=MYEXPLORER_PE_RESOURCES_COMPILED: RT_GROUP_ICON=14, RT_ICON=3, RT_MANIFEST=24");
}
