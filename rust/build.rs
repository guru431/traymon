fn main() {
    println!("cargo:rerun-if-changed=../src/app.manifest");
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        embed_manifest::embed_manifest_file("../src/app.manifest").unwrap();
    }
}
