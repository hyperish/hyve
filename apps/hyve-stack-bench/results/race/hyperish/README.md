# notes

A full-stack app made by `hyve init`: a serge UI (browser and desktop) and
the orbic backend it calls through `#[server]` functions.

```sh
hyve dev --web    # page at http://127.0.0.1:8080/ and the backend, reloaded on save
hyve dev          # the same, plus the desktop window
hyve test         # create, validate, and list notes on an in-memory database
```

Tables are created by the `.sql` files in `migrations/`, applied in name order.

The first `hyve dev` installs the tools it lacks: `serge-cli` 0.1.2,
`orbic-cli` 0.1.2, and for the browser build the Rust target
`wasm32-unknown-unknown` and `wasm-bindgen-cli` 0.2.130. They are
compiled from source, so that run takes a few minutes. They go into
`hyve-tools` in Cargo's home (`~/.cargo`), not onto your `PATH`, and tools
you installed yourself are left as they are.

`hyve dev --no-install` installs nothing and says what is missing. The
commands to install them yourself are
`cargo install serge-cli --version =0.1.2`,
`cargo install orbic-cli --version =0.1.2`,
`rustup target add wasm32-unknown-unknown` and
`cargo install wasm-bindgen-cli --version =0.2.130`.
