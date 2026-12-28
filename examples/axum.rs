//! Serve a v1 bundle as a dictionary and compress the v2 bundle against it.
//!
//! ```text
//! cargo run --example axum
//! ```
//!
//! Then, from another shell:
//!
//! ```text
//! curl -i http://127.0.0.1:3000/static/app-v1.js
//! ```

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use sharedict::{Dictionary, DictionaryStore, SharedDictionaryLayer};
use std::net::SocketAddr;

const V1: &str = "export function greet(name){return 'hello '+name+' from v1 bundle';}\n";
const V2: &str = "export function greet(name){return 'hello '+name+' from v2 bundle';}\n";

#[tokio::main]
async fn main() {
    let store = DictionaryStore::new();
    store.insert(
        Dictionary::new(V1.as_bytes(), "/static/app-*.js")
            .expect("pattern")
            .with_id("app-v1")
            .expect("id")
            .with_url("/static/app-v1.js")
            .expect("url")
            .with_max_age(std::time::Duration::from_secs(86_400)),
    );

    let app = Router::new()
        .route("/static/app-v1.js", get(|| async { js(V1) }))
        .route("/static/app-v2.js", get(|| async { js(V2) }))
        .layer(SharedDictionaryLayer::new(store));

    let addr = SocketAddr::from(([127, 0, 0, 1], 3000));
    let listener = tokio::net::TcpListener::bind(addr).await.expect("bind");
    println!("listening on http://{addr}");
    axum::serve(listener, app).await.expect("serve");
}

fn js(body: &'static str) -> Response {
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/javascript"),
    );
    response
}
