[English](README.md) | [Türkçe](README.tr.md)

# sharedict

`sharedict` is a small Rust crate for [RFC 9842 Compression Dictionary Transport](https://www.rfc-editor.org/rfc/rfc9842.html). It parses the dictionary headers, stores dictionaries, compresses responses with `dcz` / `dcb`, and exposes a Tower layer that Axum can use.

## Why RFC 9842 matters

A server can mark a response as a shared dictionary with `Use-As-Dictionary`. Later, a browser that still has that dictionary sends `Available-Dictionary` (the SHA-256 of the dictionary as an RFC 9651 byte sequence) and, when the dictionary has an id, `Dictionary-ID`. The server can then reply with `Content-Encoding: dcz` (Zstandard plus the dictionary) or `dcb` (Brotli plus the dictionary).

This is especially effective for versioned JavaScript and CSS bundles and for repeated API payloads: the previous version becomes the dictionary for the next one, so the wire format is closer to a delta than to a standalone compressed file.

RFC 9842 was published in 2025 and is shipped in Chrome and Edge. Dictionary compression is allowed only in secure contexts (HTTPS, or `localhost` during development).

## Features

- `Use-As-Dictionary`, `Available-Dictionary`, and `Dictionary-ID` parse and serialize
- Internal RFC 9651 subset parser (dictionary, string, token, byte sequence, boolean, inner list of strings)
- Documented URLPattern subset and RFC 9842 dictionary selection
- Thread-safe `DictionaryStore` with SHA-256 lookup
- `dcz` codec (default) and `dcb` codec
- Tower layer for Axum, with a configurable body-size limit

## Supported URLPattern subset

RFC 9842 uses URLPattern for `match`. This crate implements a deliberate subset:

- Patterns are resolved relative to the dictionary URL and must be same-origin. Cross-origin patterns are rejected.
- Absolute paths (`/app/*/main.js`), relative paths (`app-*.js`), and absolute `http`/`https` URLs with a matching origin.
- Pathname matching and an optional `?search` component. If the pattern omits `?…`, any query string matches.
- `*` matches any characters, including `/`.
- `:name` matches one or more characters other than `/` in a pathname, or other than `&` in a search string.
- Regular-expression groups (`(` / `)`) are rejected.
- Matching uses the percent-encoded path.

Examples that work: `/product/*`, `/app/*/main.js`, `/js/app-*.js`, `app-*.js` resolved against `/static/app-v1.js`.

Not supported: full URLPattern regexp groups, custom prefixes/suffixes beyond the syntax above, username/password, fragments, and non-HTTP schemes.

Dictionary selection follows RFC 9842 §2.2.3: a matching `match-dest` beats a dictionary without destinations, then the longest `match` string wins, then the most recently inserted dictionary.

## Installation

This crate is distributed from GitHub only.

```bash
cargo add --git https://github.com/yilmazmurad/sharedict
```

```toml
[dependencies]
sharedict = { git = "https://github.com/yilmazmurad/sharedict" }
```

Optional features:

```toml
sharedict = { git = "https://github.com/yilmazmurad/sharedict", features = ["dcz", "dcb", "tower"] }
```

## Usage

### Headers

```rust
use sharedict::{AvailableDictionary, DictionaryId, UseAsDictionary};

let advertise = UseAsDictionary::parse(r#"match="/app/*/main.js", id="v1""#)?;
let available = AvailableDictionary::parse(":pZGm1Av0IEBKARczz7exkNYsZb8LzaMrV7J32a2fFG4=:")?;
let id = DictionaryId::parse("\"dictionary-12345\"")?;
# let _ = (advertise, available, id);
# Ok::<(), sharedict::Error>(())
```

### Store

```rust
use sharedict::{Dictionary, DictionaryStore};

let store = DictionaryStore::new();
store.insert(
    Dictionary::new(b"bundle-v1".as_slice(), "/static/app-*.js")?
        .with_id("app-v1")?
        .with_url("/static/app-v1.js")?,
);
# Ok::<(), sharedict::Error>(())
```

Register the dictionary resource URL with `with_url` so the Tower layer can attach `Use-As-Dictionary` to that response.

### Codec

```rust
# #[cfg(feature = "dcz")]
# {
use sharedict::codec::dcz;

let dictionary = b"function greet(){return 'v1'}";
let body = b"function greet(){return 'v2'}";
let encoded = dcz::encode(body, dictionary)?;
assert_eq!(dcz::decode(&encoded, dictionary)?, body);
# }
# Ok::<(), sharedict::Error>(())
```

`dcb::encode` / `dcb::decode` work the same way when the `dcb` feature is enabled.

### Axum layer

```rust,ignore
use axum::Router;
use sharedict::{Dictionary, DictionaryStore, SharedDictionaryLayer};
use tower_http::services::ServeDir;

let store = DictionaryStore::new();
store.insert(
    Dictionary::new(std::fs::read("static/app-v1.js")?, "/static/app-*.js")?
        .with_id("app-v1")?
        .with_url("/static/app-v1.js")?,
);
let app = Router::new()
    .nest_service("/static", ServeDir::new("static"))
    .layer(SharedDictionaryLayer::new(store));
```

A runnable example lives in [`examples/axum.rs`](examples/axum.rs):

```bash
cargo run --example axum
```

The layer collects the response body before compressing. The default limit is 16 MiB; change it with `SharedDictionaryLayer::max_body_size`. Bodies over the limit pass through uncompressed.

Dictionary responses must be cacheable. If a dictionary was registered with `with_max_age` and the response has no `Cache-Control`, the layer adds `public, max-age=...`. Always serve dictionaries with freshness headers in production.

When a resource could have been dictionary-compressed, the layer appends `Vary: Accept-Encoding, Available-Dictionary`.

## Cargo features

| Feature | Default | Purpose |
| --- | --- | --- |
| `dcz` | yes | Zstandard dictionary codec (`Content-Encoding: dcz`) |
| `dcb` | no | Brotli dictionary codec (`Content-Encoding: dcb`) |
| `tower` | yes | `SharedDictionaryLayer` |

`--no-default-features` keeps headers, patterns, and the dictionary store.

## Browser testing

1. Serve the app over HTTPS or `http://localhost`.
2. Load the dictionary URL once so the browser can store it. The response needs `Use-As-Dictionary` and cache headers.
3. Request a matching URL. In Chrome DevTools Network, the request should include `Available-Dictionary` and `Accept-Encoding: dcz` (or `dcb`), and the response should show `Content-Encoding: dcz`.
4. `chrome://net-internals` and a NetLog dump show dictionary fetch and use events. Clear site data if a stale dictionary is reused.

## Limitations

- URLPattern support is the subset documented above, not the full WHATWG standard.
- The Tower layer buffers the whole response body before compressing.
- Cross-origin CORS policy from RFC 9842 §9.3.3 is not enforced automatically; keep dictionaries and compressed responses same-origin or apply CORS yourself.
- `dcb` uses the `brotli` crate's raw custom dictionary. That encoder was checked against the C `brotli` 1.1 decoder with a raw LZ77 dictionary.
- This crate is not published to crates.io.

## Tests

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
cargo test --no-default-features
```

MSRV is Rust 1.85.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

Copyright 2026 Murat Yılmaz.
