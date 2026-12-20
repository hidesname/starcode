fn main() {
    println!("cargo:rerun-if-changed=assets/star-code.ico");
    println!("cargo:rerun-if-changed=assets/star-code.manifest");

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/star-code.ico")
            .set_manifest_file("assets/star-code.manifest")
            .set("ProductName", "Star Code")
            .set("FileDescription", "Star Code — AI Coding Agent Desktop")
            .set("OriginalFilename", "Star Code.exe")
            .set("InternalName", "star-code")
            .set("LegalCopyright", "Copyright (c) 2026 hidesname (MIT License)");
        // Link the UAC `requireAdministrator` manifest only into the `star-code` app binary so
        // `cargo test` unit test harnesses can still run from an unelevated terminal.
        if let Err(err) = res.compile_for("star-code") {
            println!("cargo:warning=Failed to embed Windows icon/manifest/version resource: {err}");
        }
    }
}
