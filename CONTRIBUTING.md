# Contributing to BrainGraph

Contributions are welcome!

## Development Setup

```bash
git clone https://github.com/<your-handle>/braingraph.git
cd braingraph
cargo test
```

## Pull Request Checklist

1. Run `cargo fmt --all -- --check`
2. Run `cargo clippy --all-targets -- -D warnings`
3. Run `cargo test`
4. Update `tests/integration.rs` and `README.md` if adding CLI flags or MCP tools.
5. Keep BrainGraph local-first and dependency-lean — zero mandatory Python, Node, Docker, or external cloud API keys.
