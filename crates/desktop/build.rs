//! Puts the icon and the name of the variant in the Windows executable.

use std::env;

fn main() {
    println!("cargo:rerun-if-changed=../../assets/windows");
    println!("cargo:rerun-if-env-changed=VISORA_VARIANT");
    // Chosen as in the build script of `common`, which refuses the others.
    let variant = env::var("VISORA_VARIANT").or_else(|_| env::var("PROFILE"));
    let mut macros = match variant.as_deref() {
        Ok("debug") => vec!["VISORA_DEBUG".to_owned()],
        Ok("nightly") => vec!["VISORA_NIGHTLY".to_owned()],
        _ => Vec::new(),
    };
    // `26.12.1` as `26,12,1,0`, for the properties of the file.
    println!("cargo:rerun-if-env-changed=VISORA_VERSION");
    if let Ok(version) = env::var("VISORA_VERSION") {
        let numbers = version.split('.').chain(["0"; 4]).take(4);
        let numbers = numbers.collect::<Vec<_>>().join(",");
        macros.push(format!("VISORA_NUMBERS={numbers}"));
        macros.push(format!("VISORA_TEXT=\"{version}\""));
    }
    embed_resource::compile("../../assets/windows/app.rc", macros)
        .manifest_required()
        .expect("cannot compile the Windows resources");
}
