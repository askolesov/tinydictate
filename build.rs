//! Embeds the app icon (bundle/tinydictate.ico) in the Windows exe; the macOS app carries its icon in its bundle.

fn main() {
    println!("cargo:rerun-if-changed=bundle/tinydictate.rc");
    println!("cargo:rerun-if-changed=bundle/tinydictate.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let compiled = embed_resource::compile("bundle/tinydictate.rc", embed_resource::NONE);
    // Built on Windows, the icon must be there; checked from another system (no resource compiler), it is left out.
    let result = if cfg!(windows) { compiled.manifest_required() } else { compiled.manifest_optional() };
    if let Err(e) = result {
        panic!("the icon: {e}");
    }
}
