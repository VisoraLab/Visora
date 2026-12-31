//! Puts the icon of the variant in the Windows executable.

use std::env;

fn main() {
    println!("cargo:rerun-if-changed=../../assets/windows");
    println!("cargo:rerun-if-env-changed=VISORA_VARIANT");
    // Chosen as in the build script of `common`, which refuses the others.
    let variant = env::var("VISORA_VARIANT").or_else(|_| env::var("PROFILE"));
    let macros: &[&str] = match variant.as_deref() {
        Ok("debug") => &["VISORA_DEBUG"],
        Ok("nightly") => &["VISORA_NIGHTLY"],
        _ => &[],
    };
    embed_resource::compile("../../assets/windows/app.rc", macros)
        .manifest_required()
        .expect("cannot compile the Windows resources");
}
