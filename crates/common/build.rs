//! Tells the code which variant it is, and names the build for `--version`.

use std::env;

fn main() {
    // `debug`, `release` or `nightly`, given by the justfile; without it, the
    // profile. Read here only: the code sees `cfg(visora_variant = "...")`.
    println!("cargo:rerun-if-env-changed=VISORA_VARIANT");
    println!(
        r#"cargo::rustc-check-cfg=cfg(visora_variant, values("debug", "release", "nightly"))"#
    );
    let profile = env::var("PROFILE").unwrap_or_else(|_| "unknown".to_owned());
    let variant = env::var("VISORA_VARIANT").unwrap_or_else(|_| profile.clone());
    match variant.as_str() {
        "debug" | "release" | "nightly" => {
            println!(r#"cargo::rustc-cfg=visora_variant="{variant}""#);
        }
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
}
