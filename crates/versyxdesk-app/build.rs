fn main() {
    println!("cargo:rerun-if-changed=assets/versyxdesk.ico");
    println!("cargo:rerun-if-changed=assets/versyx-mark.svg");

    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        // GPUI loads numeric icon resource ID 1 (`PCWSTR(1 as _)`) for the window/taskbar icon!
        res.set_icon_with_id("assets/versyxdesk.ico", "1");
        res.set("CompanyName", "Versyx Digital");
        res.set(
            "LegalCopyright",
            "Copyright © 2026 Versyx Digital. Licensed under the Apache License, Version 2.0.",
        );
        res.set("ProductName", "VersyxDesk");
        res.set(
            "FileDescription",
            "VersyxDesk — Native Remote Desktop & AI Workbench",
        );
        res.set("OriginalFilename", "VersyxDesk.exe");
        res.set("InternalName", "versyxdesk");
        res.set(
            "Comments",
            "Native Windows GPUI remote desktop workbench (Versyx Native DXGI, Direct RDP & Direct VNC) with AI co-pilot and MCP server by Versyx Digital.",
        );
        if let Err(err) = res.compile() {
            panic!("Failed compiling Windows EXE icon & version resources: {err}");
        }
    }
}
