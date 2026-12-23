//! Embeds `roxy-can.ico` into the exe's PE resource so Explorer and
//! shortcuts show it.

fn main() {
    println!("cargo:rerun-if-changed=roxy-can.ico");
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(windows)]
    {
        let icon = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("roxy-can.ico");
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon(&icon.to_string_lossy());
        if let Err(error) = resource.compile() {
            println!("cargo:warning=没能嵌入 exe 图标: {error}");
        }
    }
}
