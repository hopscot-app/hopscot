fn main() {
    println!("cargo::rerun-if-changed=../resources/hopscot.rc");
    println!("cargo::rerun-if-changed=../resources/hopscot.ico");
    embed_resource::compile_for(
        "../resources/hopscot.rc",
        ["hopscot-ui"],
        embed_resource::NONE,
    )
    .manifest_required()
    .expect("embed the Hopscot Windows icon");
}
