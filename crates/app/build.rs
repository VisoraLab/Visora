//! Puts the icon in the Windows executable. Does nothing for other systems.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/windows");
    embed_resource::compile("../../assets/windows/app.rc", embed_resource::NONE)
        .manifest_required()
        .expect("cannot compile the Windows resources");
}
