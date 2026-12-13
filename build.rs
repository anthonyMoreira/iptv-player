fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(target_os = "windows")]
    {
        // Export NVIDIA Optimus & AMD Switchable Graphics symbols on the main executable
        // so dual-GPU laptops automatically pick the discrete GPU on double-click.
        println!("cargo:rustc-link-arg-bin=iptv-player=/EXPORT:NvOptimusEnablement");
        println!("cargo:rustc-link-arg-bin=iptv-player=/EXPORT:AmdPowerXpressRequestHighPerformance");

        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Lecteur IPTV d'Anthony");
        res.set(
            "FileDescription",
            "Lecteur IPTV d'Anthony — Windows (Xtream Codes API + libmpv)",
        );
        if let Err(e) = res.compile() {
            println!("cargo:warning=Failed to embed Windows icon resource: {e}");
        }
    }
}
