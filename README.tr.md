[English](README.md) | [Türkçe](README.tr.md)

# sharedict

`sharedict`, [RFC 9842 Compression Dictionary Transport](https://www.rfc-editor.org/rfc/rfc9842.html) için küçük bir Rust crate'idir. Sözlük başlıklarını ayrıştırır, sözlükleri saklar, yanıtları `dcz` / `dcb` ile sıkıştırır ve Axum'un kullanabileceği bir Tower katmanı sunar.

## RFC 9842 neden önemli

Sunucu bir yanıtı `Use-As-Dictionary` ile paylaşılan sözlük olarak işaretleyebilir. Sözlüğü hâlâ tutan tarayıcı sonraki istekte `Available-Dictionary` (sözlüğün SHA-256 özeti, RFC 9651 bayt dizisi) ve sözlüğün kimliği varsa `Dictionary-ID` gönderir. Sunucu da `Content-Encoding: dcz` (Zstandard + sözlük) veya `dcb` (Brotli + sözlük) ile yanıt verebilir.

Bu yöntem özellikle sürümlenmiş JavaScript/CSS paketlerinde ve tekrarlayan API yanıtlarında etkilidir: önceki sürüm bir sonrakinin sözlüğü olur, böylece hat üzerindeki veri bağımsız sıkıştırılmış dosyadan çok bir delta'ya benzer.

RFC 9842 2025'te yayımlandı ve Chrome ile Edge'de kullanılıyor. Sözlük sıkıştırması yalnızca güvenli bağlamlarda (HTTPS veya geliştirmede `localhost`) kullanılabilir.

## Özellikler

- `Use-As-Dictionary`, `Available-Dictionary` ve `Dictionary-ID` ayrıştırma ve üretme
- Dahili RFC 9651 alt kümesi (dictionary, string, token, byte sequence, boolean, string iç listesi)
- Belgelenmiş URLPattern alt kümesi ve RFC 9842 sözlük seçimi
- SHA-256 ile arama yapan iş parçacığı güvenli `DictionaryStore`
- `dcz` kodlayıcı (varsayılan) ve `dcb` kodlayıcı
- Ayarlanabilir gövde boyutu sınırına sahip Axum için Tower katmanı

## Desteklenen URLPattern alt kümesi

RFC 9842, `match` için URLPattern kullanır. Bu crate bilinçli bir alt küme uygular:

- Desenler sözlük URL'sine göre çözülür ve aynı origin'de olmalıdır. Çapraz origin desenler reddedilir.
- Mutlak yollar (`/app/*/main.js`), göreli yollar (`app-*.js`) ve origin'i uyan mutlak `http`/`https` URL'leri.
- Pathname eşlemesi ve isteğe bağlı `?search` bileşeni. Desende `?…` yoksa herhangi bir sorgu dizesi eşleşir.
- `*` `/` dahil herhangi bir karakter dizisini eşler.
- `:name` pathname içinde `/` dışındaki, search içinde `&` dışındaki bir veya daha fazla karakteri eşler.
- Düzenli ifade grupları (`(` / `)`) reddedilir.
- Eşleme, yüzde kodlamalı yol üzerinde yapılır.

Çalışan örnekler: `/product/*`, `/app/*/main.js`, `/js/app-*.js`, `/static/app-v1.js` tabanına göre `app-*.js`.

Desteklenmeyenler: tam URLPattern düzenli ifade grupları, yukarıdaki sözdiziminin ötesindeki özel önek/sonekler, kullanıcı adı/parola, fragment ve HTTP dışı şemalar.

Sözlük seçimi RFC 9842 §2.2.3'ü izler: eşleşen `match-dest` hedef belirtmeyene üstün gelir, sonra en uzun `match` dizesi, sonra en son eklenen sözlük kazanır.

## Kurulum

Bu crate yalnızca GitHub üzerinden dağıtılır.

```bash
cargo add --git https://github.com/yilmazmurad/sharedict
```

```toml
[dependencies]
sharedict = { git = "https://github.com/yilmazmurad/sharedict" }
```

İsteğe bağlı özellikler:

```toml
sharedict = { git = "https://github.com/yilmazmurad/sharedict", features = ["dcz", "dcb", "tower"] }
```

## Kullanım

### Başlıklar

```rust
use sharedict::{AvailableDictionary, DictionaryId, UseAsDictionary};

let advertise = UseAsDictionary::parse(r#"match="/app/*/main.js", id="v1""#)?;
let available = AvailableDictionary::parse(":pZGm1Av0IEBKARczz7exkNYsZb8LzaMrV7J32a2fFG4=:")?;
let id = DictionaryId::parse("\"dictionary-12345\"")?;
# let _ = (advertise, available, id);
# Ok::<(), sharedict::Error>(())
```

### Depo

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

Tower katmanının o yanıta `Use-As-Dictionary` eklemesi için sözlük kaynağının URL'sini `with_url` ile kaydedin.

### Kodlayıcı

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

`dcb` özelliği açıkken `dcb::encode` / `dcb::decode` aynı şekilde çalışır.

### Axum katmanı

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

Çalıştırılabilir örnek [`examples/axum.rs`](examples/axum.rs) içindedir:

```bash
cargo run --example axum
```

Katman sıkıştırmadan önce yanıt gövdesini toplar. Varsayılan sınır 16 MiB'dir; `SharedDictionaryLayer::max_body_size` ile değiştirilir. Sınırı aşan gövdeler sıkıştırılmadan geçer.

Sözlük yanıtları önbelleğe alınabilir olmalıdır. Sözlük `with_max_age` ile kaydedildiyse ve yanıtta `Cache-Control` yoksa katman `public, max-age=...` ekler. Üretimde sözlükleri her zaman tazelik başlıklarıyla sunun.

Bir kaynak sözlükle sıkıştırılabilirse katman `Vary: Accept-Encoding, Available-Dictionary` ekler.

## Cargo özellikleri

| Özellik | Varsayılan | Amaç |
| --- | --- | --- |
| `dcz` | evet | Zstandard sözlük kodlayıcı (`Content-Encoding: dcz`) |
| `dcb` | hayır | Brotli sözlük kodlayıcı (`Content-Encoding: dcb`) |
| `tower` | evet | `SharedDictionaryLayer` |

`--no-default-features` başlıkları, desenleri ve sözlük deposunu bırakır.

## Tarayıcıda deneme

1. Uygulamayı HTTPS veya `http://localhost` üzerinden sunun.
2. Tarayıcının saklayabilmesi için sözlük URL'sini bir kez yükleyin. Yanıtta `Use-As-Dictionary` ve önbellek başlıkları olmalıdır.
3. Eşleşen bir URL isteyin. Chrome DevTools Network'te istek `Available-Dictionary` ve `Accept-Encoding: dcz` (veya `dcb`) içermeli, yanıtta `Content-Encoding: dcz` görünmelidir.
4. `chrome://net-internals` ve NetLog dökümü sözlük getirme/kullanma olaylarını gösterir. Eski bir sözlük yeniden kullanılıyorsa site verisini temizleyin.

## Sınırlamalar

- URLPattern desteği yukarıda belgelenen alt kümedir; WHATWG standardının tamamı değildir.
- Tower katmanı sıkıştırmadan önce yanıt gövdesinin tamamını belleğe alır.
- RFC 9842 §9.3.3 çapraz origin CORS politikası otomatik uygulanmaz; sözlükleri ve sıkıştırılmış yanıtları aynı origin'de tutun veya CORS'u kendiniz uygulayın.
- `dcb`, `brotli` crate'inin ham özel sözlüğünü kullanır. Bu kodlayıcı, ham LZ77 sözlüğü ile C `brotli` 1.1 çözücüsüne karşı denendi.
- Bu crate crates.io'da yayımlanmaz.

## Testler

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
cargo test --no-default-features
```

MSRV Rust 1.85'tir.

## Lisans

[Apache License, Version 2.0](LICENSE-APACHE) veya [MIT license](LICENSE-MIT) koşullarından biriyle lisanslanmıştır.

Telif hakkı 2026 Murat Yılmaz.
