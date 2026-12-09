fn main() {
    println!("cargo:rerun-if-changed=assets/agentguac.ico");

    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        // GPUI loads numeric icon resource ID 1 (`PCWSTR(1 as _)`) for the window/taskbar icon!
        res.set_icon_with_id("assets/agentguac.ico", "1");
        res.set("CompanyName", "Versyx Digital");
        res.set(
            "LegalCopyright",
            "Copyright © 2026 Versyx Digital. All rights reserved.",
        );
        res.set("ProductName", "AgentGuac");
        res.set(
            "FileDescription",
            "AgentGuac — Agent-Native Remote Desktop Workbench",
        );
        res.set("OriginalFilename", "agentguac-app.exe");
        res.set("InternalName", "agentguac-app");
        res.set(
            "Comments",
            "Native Windows GPUI workbench for Apache Guacamole (RDP/VNC) with AI co-pilot and MCP server by Versyx Digital.",
        );
        if let Err(err) = res.compile() {
            panic!("Failed compiling Windows EXE icon & version resources: {err}");
        }
    }
}
