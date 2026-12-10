use rand::Rng;
use rand::rngs::OsRng;
use sha2::{Digest, Sha256};

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE_LENGTH: usize = 12;
const GROUP: usize = 4;
pub const TOKEN_PREFIX: &str = "sna_";
const TOKEN_LONGEST: usize = 100;

pub fn hash(text: &str) -> Vec<u8> {
    Sha256::digest(text.as_bytes()).to_vec()
}

pub fn token() -> String {
    let raw: [u8; 32] = OsRng.r#gen();
    format!("{TOKEN_PREFIX}{}", hex::encode(raw))
}

pub fn looks_like_token(raw: &str) -> bool {
    raw.len() <= TOKEN_LONGEST
        && raw
            .strip_prefix(TOKEN_PREFIX)
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric()))
}

pub fn code() -> String {
    (0..CODE_LENGTH)
        .map(|_| char::from(ALPHABET[OsRng.gen_range(0..ALPHABET.len())]))
        .collect()
}

pub fn shown(code: &str) -> String {
    let letters: Vec<char> = code.chars().collect();
    letters
        .chunks(GROUP)
        .map(|chunk| chunk.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join("-")
}

pub fn read_code(raw: &str) -> Option<String> {
    let code: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        })
        .collect();
    let known = code.bytes().all(|b| ALPHABET.contains(&b));
    (code.len() == CODE_LENGTH && known).then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn код_читается_как_его_показали() {
        for _ in 0..200 {
            let code = code();
            assert_eq!(code.len(), CODE_LENGTH);
            assert_eq!(read_code(&shown(&code)).as_deref(), Some(code.as_str()));
            assert_eq!(
                read_code(&format!(" {} \n", shown(&code).to_lowercase())).as_deref(),
                Some(code.as_str())
            );
        }
        assert_eq!(shown("K7QM4XTR9WBD"), "K7QM-4XTR-9WBD");
        assert_eq!(read_code("oiLm-4xtr-9wbd").as_deref(), Some("011M4XTR9WBD"));
    }

    #[test]
    fn чужое_на_код_и_токен_не_похоже() {
        for raw in [
            "",
            "K7QM",
            "K7QM-4XTR-9WBD-0000",
            "K7QM-4XTR-9WB$",
            "ключключключ",
        ] {
            assert_eq!(read_code(raw), None, "{raw}");
        }
        let token = token();
        assert!(looks_like_token(&token), "{token}");
        assert_eq!(token.len(), TOKEN_PREFIX.len() + 64);
        assert_ne!(token, super::token());
        for raw in ["", "sna_", "abc", "sna_a b", "sna_ключ", "xna_0123"] {
            assert!(!looks_like_token(raw), "{raw}");
        }
        assert!(!looks_like_token(&format!("sna_{}", "a".repeat(200))));
    }
}
