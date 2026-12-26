//! Names the build for `visora --version`, tells the code whether it is the
//! nightly, and puts the icon in the Windows executable.

use std::env;

fn main() {
    // `debug`, `release` or `nightly`, given by the justfile; without it, the
    // profile. Read here only: the code sees `cfg(visora_nightly)`.
    println!("cargo:rerun-if-env-changed=VISORA_VARIANT");
    println!("cargo::rustc-check-cfg=cfg(visora_nightly)");
    let profile = env::var("PROFILE").unwrap_or_else(|_| "unknown".to_owned());
    let variant = env::var("VISORA_VARIANT").unwrap_or_else(|_| profile.clone());
    match variant.as_str() {
        "debug" | "release" => {}
        "nightly" => println!("cargo::rustc-cfg=visora_nightly"),
        other => panic!("the variant is not debug, release or nightly: {other}"),
    }

    // `26.12-release-1a2b3c4`: the release, the variant and the commit. The
    // justfile gives the release and the commit; a build without it says `unknown`.
    println!("cargo:rerun-if-env-changed=VISORA_VERSION");
    println!("cargo:rerun-if-env-changed=VISORA_COMMIT");
    let given = |name| env::var(name).unwrap_or_else(|_| "unknown".to_owned());
    println!(
        "cargo:rustc-env=VISORA_FULL_VERSION={}-{variant}-{}",
        given("VISORA_VERSION"),
        given("VISORA_COMMIT"),
    );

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
