//! Tells the code which build it is, for its updates, and puts the icon in the
//! Windows executable.

use std::env;

fn main() {
    // `debug`, `release` or `nightly`, given by the justfile (see `common`).
    println!("cargo:rerun-if-env-changed=VISORA_VARIANT");
    let variant = (env::var("VISORA_VARIANT"))
        .or_else(|_| env::var("PROFILE"))
        .unwrap_or_default();

    // What orders the builds of the channel, for its updates: the `versionCode`
    // of Android, which the justfile gives to a release or a nightly. A debug
    // build never updates itself.
    println!("cargo:rerun-if-env-changed=VISORA_BUILD");
    if variant != "debug"
        && let Ok(build) = env::var("VISORA_BUILD")
    {
        let build: u64 =
            (build.parse()).unwrap_or_else(|_| panic!("the build is not a number: {build}"));
        println!("cargo:rustc-env=VISORA_BUILD={build}");
    }

    println!("cargo:rerun-if-changed=../../assets/windows");
    embed_resource::compile("../../assets/windows/app.rc", embed_resource::NONE)
        .manifest_required()
        .expect("cannot compile the Windows resources");
}
