fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_resources();
    }
}

#[cfg(windows)]
fn windows_resources() {
    use std::{env, fs, path::PathBuf};

    println!("cargo::rerun-if-changed=../../packaging/gitik.ico");
    println!("cargo::rerun-if-changed=../../packaging/windows.rc.in");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("gitik.rc");
    let version = env!("CARGO_PKG_VERSION");
    let numeric = version.split('-').next().unwrap().replace('.', ",");
    let template = include_str!("../../packaging/windows.rc.in")
        .replace("@NUMERIC@", &numeric)
        .replace("@VERSION@", version)
        .replace("@AUTHORS@", env!("CARGO_PKG_AUTHORS"))
        .replace("@LICENSE@", env!("CARGO_PKG_LICENSE"));
    fs::write(&out, template).expect("write Gitik resources");
    embed_resource::compile_for(
        out,
        ["gitik"],
        embed_resource::ParamsIncludeDirs(["../../packaging"]),
    )
    .manifest_required()
    .expect("compile Gitik icon and version information");
}
