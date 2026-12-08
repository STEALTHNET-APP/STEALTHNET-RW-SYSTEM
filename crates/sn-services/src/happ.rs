use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rsa::pkcs8::DecodePublicKey;
use rsa::rand_core::OsRng;
use rsa::{Pkcs1v15Encrypt, RsaPublicKey};
use std::sync::LazyLock;

pub const CRYPT4_PREFIX: &str = "happ://crypt4/";

const KEY_V4: &str = concat!(
    "MIICIjANBgkqhkiG9w0BAQEFAAOCAg8AMIICCgKCAgEA3UZ0M3L4K+WjM3vkbQnz",
    "ozHg/cRbEXvQ6i4A8RVN4OM3rK9kU01FdjyoIgywve8OEKsFnVwERZAQZ1Trv60B",
    "hmaM76QQEE+EUlIOL9EpwKWGtTL5lYC1sT9XJMNP3/CI0gP5wwQI88cY/xedpOEB",
    "W72EmOOShHUm/b/3m+HPmqwc4ugKj5zWV5SyiT829aFA5DxSjmIIFBAms7DafmSq",
    "LFTYIQL5cShDY2u+/sqyAw9yZIOoqW2TFIgIHhLPWek/ocDU7zyOrlu1E0SmcQQb",
    "LFqHq02fsnH6IcqTv3N5Adb/CkZDDQ6HvQVBmqbKZKf7ZdXkqsc/Zw27xhG7OfXC",
    "tUmWsiL7zA+KoTd3avyOh93Q9ju4UQsHthL3Gs4vECYOCS9dsXXSHEY/1ngU/hjO",
    "WFF8QEE/rYV6nA4PTyUvo5RsctSQL/9DJX7XNh3zngvif8LsCN2MPvx6X+zLouBX",
    "zgBkQ9DFfZAGLWf9TR7KVjZC/3NsuUCDoAOcpmN8pENBbeB0puiKMMWSvll36+2M",
    "YR1Xs0MgT8Y9TwhE2+TnnTJOhzmHi/BxiUlY/w2E0s4ax9GHAmX0wyF4zeV7kDkc",
    "vHuEdc0d7vDmdw0oqCqWj0Xwq86HfORu6tm1A8uRATjb4SzjTKclKuoElVAVa5Jo",
    "oh/uZMozC65SmDw+N5p6Su8CAwEAAQ==",
);

static KEY: LazyLock<Option<RsaPublicKey>> = LazyLock::new(|| {
    let der = STANDARD.decode(KEY_V4).ok()?;
    RsaPublicKey::from_public_key_der(&der).ok()
});

pub fn crypt4(url: &str) -> Option<String> {
    if url.is_empty() {
        return None;
    }
    seal(KEY.as_ref()?, url)
}

fn seal(key: &RsaPublicKey, url: &str) -> Option<String> {
    let sealed = key
        .encrypt(&mut OsRng, Pkcs1v15Encrypt, url.as_bytes())
        .ok()?;
    Some(format!("{CRYPT4_PREFIX}{}", STANDARD.encode(sealed)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsa::RsaPrivateKey;
    use rsa::traits::PublicKeyParts;

    const URL: &str = "https://sub.example.com/short931";

    fn body(link: &str) -> Vec<u8> {
        let encoded = link.strip_prefix(CRYPT4_PREFIX).expect(link);
        STANDARD.decode(encoded).expect(link)
    }

    #[test]
    fn ключ_happ_v4_на_4096_бит() {
        let key = KEY.as_ref().expect("ключ Happ v4 не разобрался");
        assert_eq!(key.n().bits(), 4096);
        assert_eq!(key.e(), &rsa::BigUint::from(65537u32));
    }

    #[test]
    fn ссылка_crypt4_каждый_раз_новая_и_на_512_байт() {
        let first = crypt4(URL).unwrap();
        let second = crypt4(URL).unwrap();
        assert_ne!(first, second);
        for link in [&first, &second] {
            assert!(
                link.chars()
                    .skip(CRYPT4_PREFIX.len())
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=')),
                "{link}"
            );
            assert_eq!(body(link).len(), 512);
            assert!(!link.contains("sub.example.com"), "{link}");
        }
        assert_eq!(crypt4(""), None);
    }

    #[test]
    fn длинную_ссылку_не_зашифровать() {
        let fits = format!("https://sub.example.com/{}", "a".repeat(501 - 24));
        assert_eq!(fits.len(), 501);
        assert!(crypt4(&fits).is_some());
        let long = format!("{fits}a");
        assert_eq!(crypt4(&long), None);
    }

    #[test]
    fn закрытый_ключ_возвращает_исходную_ссылку() {
        let private = RsaPrivateKey::new(&mut OsRng, 1024).unwrap();
        let link = seal(&RsaPublicKey::from(&private), URL).unwrap();
        let sealed = body(&link);
        assert_eq!(sealed.len(), 128);
        let opened = private.decrypt(Pkcs1v15Encrypt, &sealed).unwrap();
        assert_eq!(opened, URL.as_bytes());
    }
}
