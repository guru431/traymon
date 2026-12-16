fn main() {
    println!("cargo:rerun-if-changed=../shared/app.manifest");
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        embed_manifest::embed_manifest_file("../shared/app.manifest").unwrap();
    }
}
