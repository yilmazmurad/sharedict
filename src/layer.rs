//! Tower layer that advertises dictionaries and applies `dcz` / `dcb`.

use crate::accept::negotiate;
use crate::headers::{
    AVAILABLE_DICTIONARY, AvailableDictionary, DICTIONARY_ID, DictionaryId, USE_AS_DICTIONARY,
};
use crate::pattern::dest_matches;
use crate::store::{Dictionary, DictionaryStore};
use bytes::Bytes;
use http::header::{
    ACCEPT_ENCODING, CACHE_CONTROL, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, HeaderValue,
    VARY,
};
use http::{Request, Response, StatusCode};
use http_body::{Body, Frame, SizeHint};
use http_body_util::BodyExt;
use pin_project_lite::pin_project;
use std::error::Error as StdError;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use tower_layer::Layer;
use tower_service::Service;

/// Default maximum response body collected before dictionary compression.
pub const DEFAULT_MAX_BODY_SIZE: usize = 16 * 1024 * 1024;

/// Boxed error used by [`SharedDictionaryBody`].
pub type BoxError = Box<dyn StdError + Send + Sync>;

pin_project! {
    /// Response body produced by [`SharedDictionaryLayer`].
    pub struct SharedDictionaryBody {
        #[pin]
        inner: http_body_util::combinators::UnsyncBoxBody<Bytes, BoxError>,
    }
}

impl SharedDictionaryBody {
    fn new<B>(body: B) -> Self
    where
        B: Body<Data = Bytes> + Send + 'static,
        B::Error: Into<BoxError>,
    {
        Self {
            inner: body.map_err(Into::into).boxed_unsync(),
        }
    }

    fn from_bytes(bytes: Bytes) -> Self {
        Self::new(http_body_util::Full::new(bytes))
    }
}

impl Body for SharedDictionaryBody {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        self.project().inner.poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

/// Tower [`Layer`] that implements the server side of RFC 9842.
///
/// On dictionary URLs the layer adds `Use-As-Dictionary`. When a request carries
/// a matching `Available-Dictionary`, an accepted dictionary coding, and a
/// compressible unencoded response, the body is collected (up to
/// [`SharedDictionaryLayer::max_body_size`]) and compressed.
///
/// Dictionary responses must be cacheable. If a registered dictionary has
/// [`crate::Dictionary::with_max_age`] and the response has no `Cache-Control`,
/// the layer adds `public, max-age=...`.
///
/// ```
/// use sharedict::{Dictionary, DictionaryStore, SharedDictionaryLayer};
///
/// let store = DictionaryStore::new();
/// store.insert(
///     Dictionary::new(b"v1".as_slice(), "/static/app-*.js")
///         .unwrap()
///         .with_url("/static/app-v1.js")
///         .unwrap(),
/// );
/// let _layer = SharedDictionaryLayer::new(store);
/// ```
#[derive(Debug, Clone)]
pub struct SharedDictionaryLayer {
    store: DictionaryStore,
    max_body_size: usize,
}

impl SharedDictionaryLayer {
    /// Create a layer backed by `store`.
    #[must_use]
    pub fn new(store: DictionaryStore) -> Self {
        Self {
            store,
            max_body_size: DEFAULT_MAX_BODY_SIZE,
        }
    }

    /// Set the maximum response body size that will be collected and compressed.
    /// Larger bodies pass through uncompressed.
    #[must_use]
    pub fn max_body_size(mut self, max_body_size: usize) -> Self {
        self.max_body_size = max_body_size;
        self
    }
}

impl<S> Layer<S> for SharedDictionaryLayer {
    type Service = SharedDictionary<S>;

    fn layer(&self, inner: S) -> Self::Service {
        SharedDictionary {
            inner,
            store: self.store.clone(),
            max_body_size: self.max_body_size,
        }
    }
}

/// Service produced by [`SharedDictionaryLayer`].
#[derive(Debug, Clone)]
pub struct SharedDictionary<S> {
    inner: S,
    store: DictionaryStore,
    max_body_size: usize,
}

impl<S, ReqBody, ResBody> Service<Request<ReqBody>> for SharedDictionary<S>
where
    S: Service<Request<ReqBody>, Response = Response<ResBody>> + Clone + Send + 'static,
    S::Future: Send + 'static,
    S::Error: Send + 'static,
    ReqBody: Send + 'static,
    ResBody: Body<Data = Bytes> + Send + 'static,
    ResBody::Error: Into<BoxError>,
{
    type Response = Response<SharedDictionaryBody>;
    type Error = S::Error;
    type Future = SharedDictionaryFuture<S::Future, S::Error>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request<ReqBody>) -> Self::Future {
        let path = request_target(&request);
        let dest = request
            .headers()
            .get("sec-fetch-dest")
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
        let available = request
            .headers()
            .get(AVAILABLE_DICTIONARY)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| AvailableDictionary::parse(v).ok());
        let dictionary_id = request
            .headers()
            .get(DICTIONARY_ID)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| DictionaryId::parse(v).ok());
        let accept = request
            .headers()
            .get(ACCEPT_ENCODING)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();

        SharedDictionaryFuture {
            inner: InnerState::First {
                fut: Box::pin(self.inner.call(request)),
            },
            store: self.store.clone(),
            max_body_size: self.max_body_size,
            path,
            dest,
            available,
            dictionary_id,
            accept,
        }
    }
}

enum InnerState<F, E> {
    First {
        fut: Pin<Box<F>>,
    },
    Second {
        fut: Pin<Box<dyn Future<Output = Result<Response<SharedDictionaryBody>, E>> + Send>>,
    },
    Done,
}

pin_project! {
    /// Future returned by [`SharedDictionary`].
    pub struct SharedDictionaryFuture<F, E> {
        inner: InnerState<F, E>,
        store: DictionaryStore,
        max_body_size: usize,
        path: String,
        dest: Option<String>,
        available: Option<AvailableDictionary>,
        dictionary_id: Option<DictionaryId>,
        accept: String,
    }
}

impl<F, ResBody, E> Future for SharedDictionaryFuture<F, E>
where
    F: Future<Output = Result<Response<ResBody>, E>>,
    ResBody: Body<Data = Bytes> + Send + 'static,
    ResBody::Error: Into<BoxError>,
{
    type Output = Result<Response<SharedDictionaryBody>, E>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.project();
        loop {
            match this.inner {
                InnerState::First { fut } => match fut.as_mut().poll(cx) {
                    Poll::Pending => return Poll::Pending,
                    Poll::Ready(Err(err)) => {
                        *this.inner = InnerState::Done;
                        return Poll::Ready(Err(err));
                    }
                    Poll::Ready(Ok(response)) => {
                        let ctx = ApplyContext {
                            store: this.store.clone(),
                            max_body_size: *this.max_body_size,
                            path: this.path.clone(),
                            dest: this.dest.clone(),
                            available: *this.available,
                            dictionary_id: this.dictionary_id.clone(),
                            accept: this.accept.clone(),
                        };
                        *this.inner = InnerState::Second {
                            fut: Box::pin(async move { Ok(apply_dictionary(response, ctx).await) }),
                        };
                    }
                },
                InnerState::Second { fut } => match fut.as_mut().poll(cx) {
                    Poll::Pending => return Poll::Pending,
                    Poll::Ready(result) => {
                        *this.inner = InnerState::Done;
                        return Poll::Ready(result);
                    }
                },
                InnerState::Done => {
                    panic!("SharedDictionaryFuture polled after completion")
                }
            }
        }
    }
}

struct ApplyContext {
    store: DictionaryStore,
    max_body_size: usize,
    path: String,
    dest: Option<String>,
    available: Option<AvailableDictionary>,
    dictionary_id: Option<DictionaryId>,
    accept: String,
}

async fn apply_dictionary<ResBody>(
    response: Response<ResBody>,
    ctx: ApplyContext,
) -> Response<SharedDictionaryBody>
where
    ResBody: Body<Data = Bytes> + Send + 'static,
    ResBody::Error: Into<BoxError>,
{
    let ApplyContext {
        store,
        max_body_size,
        path,
        dest,
        available,
        dictionary_id,
        accept,
    } = ctx;
    let (mut parts, body) = response.into_parts();

    if let Some(dictionary) = store.dictionary_for_url(&path) {
        if let Ok(header) = dictionary.use_as_dictionary() {
            if let Ok(value) = header.to_http_header_value() {
                parts.headers.insert(USE_AS_DICTIONARY, value);
            }
        }
        if let Some(max_age) = dictionary.max_age() {
            if !parts.headers.contains_key(CACHE_CONTROL) {
                if let Ok(value) =
                    HeaderValue::from_str(&format!("public, max-age={}", max_age.as_secs()))
                {
                    parts.headers.insert(CACHE_CONTROL, value);
                }
            }
        }
    }

    let could_compress = store.could_compress(&path, dest.as_deref());
    if could_compress {
        append_vary(&mut parts.headers);
    }

    let already_encoded = parts.headers.contains_key(CONTENT_ENCODING);
    let compressible = is_compressible_response(parts.status, &parts.headers);
    let coding = negotiate(&accept, cfg!(feature = "dcz"), cfg!(feature = "dcb"));

    let selected = available.and_then(|avail| {
        let dict = store.get_by_hash(avail.hash)?;
        if dictionary_matches_request(&dict, &path, dest.as_deref()) {
            if let (Some(req_id), Some(dict_id)) = (dictionary_id.as_ref(), dict.id()) {
                if req_id.as_str() != dict_id {
                    return None;
                }
            }
            Some(dict)
        } else {
            None
        }
    });

    let should_compress =
        selected.is_some() && coding.is_some() && !already_encoded && compressible;

    if !should_compress {
        return Response::from_parts(parts, SharedDictionaryBody::new(body));
    }

    let collected = match collect_limited(body, max_body_size).await {
        Ok(CollectResult::Complete(bytes)) => bytes,
        Ok(CollectResult::TooLarge(bytes)) => {
            return Response::from_parts(parts, SharedDictionaryBody::from_bytes(bytes));
        }
        Err(_) => {
            parts.status = StatusCode::INTERNAL_SERVER_ERROR;
            parts.headers.remove(CONTENT_LENGTH);
            return Response::from_parts(parts, SharedDictionaryBody::from_bytes(Bytes::new()));
        }
    };

    let dict = selected.expect("dictionary selected");
    let coding = coding.expect("coding negotiated");
    let encoded = match coding {
        #[cfg(feature = "dcz")]
        "dcz" => crate::codec::dcz::encode(&collected, dict.bytes()),
        #[cfg(feature = "dcb")]
        "dcb" => crate::codec::dcb::encode(&collected, dict.bytes()),
        _ => {
            return Response::from_parts(parts, SharedDictionaryBody::from_bytes(collected));
        }
    };

    match encoded {
        Ok(payload) => {
            parts.headers.remove(CONTENT_LENGTH);
            if let Ok(value) = HeaderValue::from_str(coding) {
                parts.headers.insert(CONTENT_ENCODING, value);
            }
            append_vary(&mut parts.headers);
            Response::from_parts(
                parts,
                SharedDictionaryBody::from_bytes(Bytes::from(payload)),
            )
        }
        Err(_) => Response::from_parts(parts, SharedDictionaryBody::from_bytes(collected)),
    }
}

fn dictionary_matches_request(dict: &Dictionary, path: &str, dest: Option<&str>) -> bool {
    dest_matches(dict.match_dest(), dest)
        && dict
            .compiled_pattern()
            .map(|pattern| pattern.matches(path))
            .unwrap_or(false)
}

fn request_target<B>(request: &Request<B>) -> String {
    request
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str().to_string())
        .unwrap_or_else(|| request.uri().path().to_string())
}

fn is_compressible_response(status: StatusCode, headers: &http::HeaderMap) -> bool {
    if !status.is_success() || status == StatusCode::NO_CONTENT {
        return false;
    }
    let Some(value) = headers.get(CONTENT_TYPE) else {
        return true;
    };
    let Ok(ct) = value.to_str() else {
        return false;
    };
    let mime = ct
        .split(';')
        .next()
        .unwrap_or(ct)
        .trim()
        .to_ascii_lowercase();
    mime.starts_with("text/")
        || matches!(
            mime.as_str(),
            "application/javascript"
                | "application/json"
                | "application/xml"
                | "application/xhtml+xml"
                | "application/wasm"
                | "image/svg+xml"
                | "application/manifest+json"
        )
}

fn append_vary(headers: &mut http::HeaderMap) {
    let mut tokens: Vec<String> = headers
        .get_all(VARY)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .collect();
    if tokens.iter().any(|t| t == "*") {
        return;
    }
    for needed in ["Accept-Encoding", "Available-Dictionary"] {
        if !tokens.iter().any(|t| t.eq_ignore_ascii_case(needed)) {
            tokens.push(needed.to_string());
        }
    }
    if let Ok(value) = HeaderValue::from_str(&tokens.join(", ")) {
        headers.insert(VARY, value);
    }
}

enum CollectResult {
    Complete(Bytes),
    TooLarge(Bytes),
}

async fn collect_limited<B>(body: B, limit: usize) -> Result<CollectResult, BoxError>
where
    B: Body<Data = Bytes> + Send + 'static,
    B::Error: Into<BoxError>,
{
    let collected = body.collect().await.map_err(Into::into)?.to_bytes();
    if collected.len() > limit {
        Ok(CollectResult::TooLarge(collected))
    } else {
        Ok(CollectResult::Complete(collected))
    }
}
