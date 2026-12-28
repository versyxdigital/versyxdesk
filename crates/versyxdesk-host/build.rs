fn main() {
    println!("cargo:rerun-if-changed=../versyxdesk-app/assets/versyxdesk.ico");

    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon_with_id("../versyxdesk-app/assets/versyxdesk.ico", "1");
        res.set("CompanyName", "Versyx Digital");
        res.set(
            "LegalCopyright",
            "Copyright © 2026 Versyx Digital. Licensed under the Apache License, Version 2.0.",
        );
        res.set("ProductName", "VersyxDesk Host");
        res.set(
            "FileDescription",
            "VersyxDesk Native Host — Zero-Config Windows DXGI Remote Desktop Agent",
        );
        res.set("OriginalFilename", "VersyxDesk-Host.exe");
        res.set("InternalName", "versyxdesk-host");
        res.set(
            "Comments",
            "Lightweight pure-Rust Windows DXGI streaming host agent for VersyxDesk (TLS 1.3 + dirty-rect streaming, clipboard sync, file transfer) by Versyx Digital.",
        );
        if let Err(err) = res.compile() {
            panic!("Failed compiling Windows EXE icon & version resources for versyxdesk-host: {err}");
        }
    }
}
