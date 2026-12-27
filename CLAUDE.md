# CLAUDE.md

@AGENTS.md

## Quick Navigation for Claude Code

- **Architecture, crate boundaries & threading:** [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- **MCP server (16 tools), REST API & AI providers:** [docs/AGENT-API.md](docs/AGENT-API.md)
- **Versyx Native v2 wire protocol & DXGI host:** [docs/NATIVE-PROTOCOL.md](docs/NATIVE-PROTOCOL.md)
- **GPUI layout cookbook & Versyx monochrome theme:** [docs/UI-GUIDE.md](docs/UI-GUIDE.md)
- **Contributor & CI/release workflow:** [CONTRIBUTING.md](CONTRIBUTING.md)
- **Archived accepted implementation plans:** [docs/history/plans/README.md](docs/history/plans/README.md) (standing rule: copy finalized plans here)

### Fast Verification Loop

```powershell
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace

# Reclaim disk space when finished iterating (or `cargo clean` before fresh release builds)
cargo clean --profile dev
```
