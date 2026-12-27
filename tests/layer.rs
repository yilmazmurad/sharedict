//! Tower layer integration tests using `oneshot` (no network).

#![cfg(all(feature = "tower", feature = "dcz"))]

use bytes::Bytes;
use http::header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, VARY};
use http::{Request, Response, StatusCode};
use http_body_util::{BodyExt, Full};
use sharedict::codec::dcz;
use sharedict::{
    AVAILABLE_DICTIONARY, AvailableDictionary, Dictionary, DictionaryStore, SharedDictionaryLayer,
    USE_AS_DICTIONARY,
};
use std::convert::Infallible;
use tower::Layer;
use tower::ServiceExt;

const DICT_PATH: &str = "/static/app-v1.js";
const BUNDLE_PATH: &str = "/static/app-v2.js";
const V1: &[u8] = b"export function greet(name){return 'hello '+name+' from v1 bundle';}\n";
const V2: &[u8] = b"export function greet(name){return 'hello '+name+' from v2 bundle';}\n";

fn store() -> DictionaryStore {
    let store = DictionaryStore::new();
    store.insert(
        Dictionary::new(V1, "/static/app-*.js")
            .unwrap()
            .with_id("app-v1")
            .unwrap()
            .with_url(DICT_PATH)
            .unwrap(),
    );
    store
}

fn app(
    store: DictionaryStore,
) -> impl tower::Service<
    Request<Full<Bytes>>,
    Response = Response<sharedict::SharedDictionaryBody>,
    Error = Infallible,
> + Clone {
    SharedDictionaryLayer::new(store).layer(tower::service_fn(
        |req: Request<Full<Bytes>>| async move {
            let path = req.uri().path();
            let (status, body, content_type) = match path {
                DICT_PATH => (StatusCode::OK, V1, "application/javascript"),
                BUNDLE_PATH => (StatusCode::OK, V2, "application/javascript"),
                "/static/already.js" => (StatusCode::OK, V2, "application/javascript"),
                _ => (StatusCode::NOT_FOUND, b"missing".as_slice(), "text/plain"),
            };
            let mut response = Response::new(Full::new(Bytes::from_static(body)));
            *response.status_mut() = status;
            response
                .headers_mut()
                .insert(CONTENT_TYPE, content_type.parse().unwrap());
            response
                .headers_mut()
                .insert(CONTENT_LENGTH, body.len().to_string().parse().unwrap());
            if path == "/static/already.js" {
                response
                    .headers_mut()
                    .insert(CONTENT_ENCODING, "gzip".parse().unwrap());
            }
            Ok::<_, Infallible>(response)
        },
    ))
}

async fn body_bytes(response: Response<sharedict::SharedDictionaryBody>) -> Bytes {
    response.into_body().collect().await.unwrap().to_bytes()
}

#[tokio::test]
async fn advertises_dictionary() {
    let response = app(store())
        .oneshot(
            Request::builder()
                .uri(DICT_PATH)
                .body(Full::new(Bytes::new()))
                .unwrap(),
        )
        .await
        .unwrap();
    let header = response
        .headers()
        .get(USE_AS_DICTIONARY)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(header.contains("match=\"/static/app-*.js\""));
    assert!(header.contains("id=\"app-v1\""));
    assert_eq!(body_bytes(response).await.as_ref(), V1);
}

#[tokio::test]
async fn dcz_round_trip_equals_original() {
    let hash = AvailableDictionary::from_hash(sharedict::DictionaryHash::of(V1));
    let response = app(store())
        .oneshot(
            Request::builder()
                .uri(BUNDLE_PATH)
                .header(ACCEPT_ENCODING, "gzip, dcz")
                .header(AVAILABLE_DICTIONARY, hash.to_header_value())
                .header("dictionary-id", "\"app-v1\"")
                .header("sec-fetch-dest", "script")
                .body(Full::new(Bytes::new()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.headers().get(CONTENT_ENCODING).unwrap(), "dcz");
    assert!(response.headers().get(CONTENT_LENGTH).is_none());
    let vary = response.headers().get(VARY).unwrap().to_str().unwrap();
    assert!(vary.to_ascii_lowercase().contains("accept-encoding"));
    assert!(vary.to_ascii_lowercase().contains("available-dictionary"));
    let encoded = body_bytes(response).await;
    assert_eq!(dcz::decode(&encoded, V1).unwrap(), V2);
}

#[tokio::test]
async fn hash_mismatch_passthrough() {
    let hash = AvailableDictionary::from_hash(sharedict::DictionaryHash::of(b"nope"));
    let response = app(store())
        .oneshot(
            Request::builder()
                .uri(BUNDLE_PATH)
                .header(ACCEPT_ENCODING, "dcz")
                .header(AVAILABLE_DICTIONARY, hash.to_header_value())
                .body(Full::new(Bytes::new()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(response.headers().get(CONTENT_ENCODING).is_none());
    assert_eq!(body_bytes(response).await.as_ref(), V2);
}

#[tokio::test]
async fn pattern_mismatch_passthrough() {
    let hash = AvailableDictionary::from_hash(sharedict::DictionaryHash::of(V1));
    let response = app(store())
        .oneshot(
            Request::builder()
                .uri("/other/app-v2.js")
                .header(ACCEPT_ENCODING, "dcz")
                .header(AVAILABLE_DICTIONARY, hash.to_header_value())
                .body(Full::new(Bytes::new()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(response.headers().get(CONTENT_ENCODING).is_none());
}

#[tokio::test]
async fn missing_accept_encoding_passthrough() {
    let hash = AvailableDictionary::from_hash(sharedict::DictionaryHash::of(V1));
    let response = app(store())
        .oneshot(
            Request::builder()
                .uri(BUNDLE_PATH)
                .header(AVAILABLE_DICTIONARY, hash.to_header_value())
                .body(Full::new(Bytes::new()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(response.headers().get(CONTENT_ENCODING).is_none());
    let vary = response.headers().get(VARY).unwrap().to_str().unwrap();
    assert!(vary.to_ascii_lowercase().contains("available-dictionary"));
    assert_eq!(body_bytes(response).await.as_ref(), V2);
}

#[tokio::test]
async fn already_encoded_passthrough() {
    let hash = AvailableDictionary::from_hash(sharedict::DictionaryHash::of(V1));
    let response = app(store())
        .oneshot(
            Request::builder()
                .uri("/static/already.js")
                .header(ACCEPT_ENCODING, "dcz")
                .header(AVAILABLE_DICTIONARY, hash.to_header_value())
                .body(Full::new(Bytes::new()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.headers().get(CONTENT_ENCODING).unwrap(), "gzip");
    assert_eq!(body_bytes(response).await.as_ref(), V2);
}

#[tokio::test]
async fn vary_is_added_when_resource_could_be_compressed() {
    let response = app(store())
        .oneshot(
            Request::builder()
                .uri(BUNDLE_PATH)
                .body(Full::new(Bytes::new()))
                .unwrap(),
        )
        .await
        .unwrap();
    let vary = response.headers().get(VARY).unwrap().to_str().unwrap();
    assert!(vary.to_ascii_lowercase().contains("accept-encoding"));
    assert!(vary.to_ascii_lowercase().contains("available-dictionary"));
}
