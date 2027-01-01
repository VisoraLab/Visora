//! Compiles the crate again when a text or a language is added.

fn main() {
    println!("cargo::rerun-if-changed=../../i18n");
}
