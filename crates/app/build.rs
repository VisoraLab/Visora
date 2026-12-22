//! Names the build for `visora --version`, and puts the icon in the Windows
//! executable.

use std::env;

fn main() {
    // `26.12-1a2b3c4-release`: the release, the commit and the profile. The
    // justfile gives the first two; a build without it says `unknown`.
    println!("cargo:rerun-if-env-changed=VISORA_VERSION");
    println!("cargo:rerun-if-env-changed=VISORA_COMMIT");
    let given = |name| env::var(name).unwrap_or_else(|_| "unknown".to_owned());
    let profile = env::var("PROFILE").unwrap_or_else(|_| "unknown".to_owned());
    println!(
        "cargo:rustc-env=VISORA_FULL_VERSION={}-{}-{profile}",
        given("VISORA_VERSION"),
        given("VISORA_COMMIT"),
    );

    println!("cargo:rerun-if-changed=../../assets/windows");
    embed_resource::compile("../../assets/windows/app.rc", embed_resource::NONE)
        .manifest_required()
        .expect("cannot compile the Windows resources");
}
