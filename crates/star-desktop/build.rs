fn main() {
    println!("cargo:rerun-if-changed=assets/star-code.ico");

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/star-code.ico")
            .set("ProductName", "Star Code")
            .set("FileDescription", "Star Code — AI Coding Agent Desktop")
            .set("OriginalFilename", "Star Code.exe")
            .set("InternalName", "star-code")
            .set("LegalCopyright", "Copyright (c) 2026 hidesname (MIT License)");
        if let Err(err) = res.compile() {
            println!("cargo:warning=Failed to embed Windows icon/version resource: {err}");
        }
    }
}
