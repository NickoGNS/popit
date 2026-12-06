fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/popit.rc");
    embed_resource::compile("assets/popit.rc", embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
