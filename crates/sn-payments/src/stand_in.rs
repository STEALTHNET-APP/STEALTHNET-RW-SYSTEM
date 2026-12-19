use sha2::{Digest, Sha256};
use uuid::Uuid;

pub const DOMAINS: [&str; 3] = ["gmail.com", "mail.ru", "ya.ru"];
const LETTERS: &[u8; 26] = b"abcdefghijklmnopqrstuvwxyz";
const ALPHABET: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";
const SHORTEST: usize = 12;
const LONGEST: usize = 16;

pub fn email(seed: Uuid) -> String {
    let digest = Sha256::digest(seed.as_bytes());
    let len = SHORTEST + usize::from(digest[0]) % (LONGEST - SHORTEST + 1);
    let first = char::from(LETTERS[usize::from(digest[1]) % LETTERS.len()]);
    let rest = digest[2..len + 1]
        .iter()
        .map(|b| char::from(ALPHABET[usize::from(*b) % ALPHABET.len()]));
    let local: String = std::iter::once(first).chain(rest).collect();
    let domain = DOMAINS[usize::from(digest[31]) % DOMAINS.len()];
    format!("{local}@{domain}")
}

pub fn is_stand_in(address: &str) -> bool {
    address.split_once('@').is_some_and(|(local, domain)| {
        DOMAINS.contains(&domain)
            && (SHORTEST..=LONGEST).contains(&local.len())
            && local.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
            && local
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn looks_like_a_long_random_mailbox_on_a_public_service() {
        for _ in 0..500 {
            let address = email(Uuid::new_v4());
            let (local, domain) = address.split_once('@').unwrap();
            assert!(DOMAINS.contains(&domain), "{address}");
            assert!((SHORTEST..=LONGEST).contains(&local.len()), "{address}");
            assert!(local.as_bytes()[0].is_ascii_lowercase(), "{address}");
            assert!(
                local
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()),
                "{address}"
            );
            assert!(is_stand_in(&address), "{address}");
        }
    }

    #[test]
    fn tells_made_up_addresses_from_real_ones() {
        let made = email(Uuid::from_u128(7));
        assert!(is_stand_in(&made), "{made}");
        let (local, domain) = made.split_once('@').unwrap();
        for address in [
            "anna@example.com".to_string(),
            format!("{local}@example.com"),
            format!("{}@{domain}", &local[..8]),
            format!("{local}{}@{domain}", "x".repeat(LONGEST + 1 - local.len())),
            format!("7{}@{domain}", &local[1..]),
            format!("{}@{domain}", local.to_uppercase()),
            format!("{}-{}@{domain}", &local[..6], &local[7..]),
            local.to_string(),
        ] {
            assert!(!is_stand_in(&address), "{address}");
        }
    }

    #[test]
    fn same_payment_keeps_its_address_and_another_gets_a_new_one() {
        let seed = Uuid::new_v4();
        assert_eq!(email(seed), email(seed));
        assert_ne!(email(seed), email(Uuid::new_v4()));
    }

    #[test]
    fn uses_every_domain_and_length() {
        let mut domains = HashSet::new();
        let mut lengths = HashSet::new();
        for n in 0..2_000u128 {
            let address = email(Uuid::from_u128(n));
            let (local, domain) = address.split_once('@').unwrap();
            domains.insert(domain.to_string());
            lengths.insert(local.len());
        }
        assert_eq!(domains.len(), DOMAINS.len());
        assert_eq!(lengths.len(), LONGEST - SHORTEST + 1);
    }
}
