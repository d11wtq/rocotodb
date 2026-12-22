# tbd

A relational database built on the relational model (not SQL), with a
Tutorial D-style query language. Experimental.

```
cargo run -p tbd-server -- --data ./data
cargo run -p tbd-cli -- examples/users_orders.td
cargo run -p tbd-cli -- examples/wasm.td   # operators written in WebAssembly
```

See [ARCHITECTURE.md](ARCHITECTURE.md).
