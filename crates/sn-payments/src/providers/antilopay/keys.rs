use crate::error::{PaymentError, PaymentResult};
use base64::Engine;
use base64::alphabet;
use base64::engine::general_purpose::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use rsa::pkcs1::{DecodeRsaPrivateKey, RsaPublicKeyRef};
use rsa::pkcs8::der::Decode;
use rsa::pkcs8::{DecodePrivateKey, SubjectPublicKeyInfoRef};
use rsa::sha2::Sha256;
use rsa::traits::PublicKeyParts;
use rsa::{BoxedUint, PrivateKey, PublicKey};
use std::ops::RangeInclusive;

const MODULUS_BITS: RangeInclusive<usize> = 496..=4096;
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

fn decoded(raw: &str) -> Option<Vec<u8>> {
    let raw = raw.replace("\\n", "").replace("\\r", "");
    let body = match raw.split_once("-----BEGIN ") {
        Some((_, rest)) => rest.split_once("-----")?.1,
        None => raw.as_str(),
    };
    let body = body.split_once("-----END ").map_or(body, |(body, _)| body);
    let compact: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    BASE64.decode(compact.as_bytes()).ok()
}

fn fits(key: &impl PublicKeyParts) -> bool {
    MODULUS_BITS.contains(&(key.n().bit_width() as usize))
}

fn private_key(raw: &str) -> Option<PrivateKey> {
    let der = decoded(raw)?;
    PrivateKey::from_pkcs8_der(&der)
        .ok()
        .or_else(|| PrivateKey::from_pkcs1_der(&der).ok())
        .filter(fits)
}

fn public_key(raw: &str) -> Option<PublicKey> {
    let der = decoded(raw)?;
    let bytes = match SubjectPublicKeyInfoRef::from_der(&der) {
        Ok(spki) => {
            if spki.algorithm != rsa::pkcs1::ALGORITHM_ID {
                return None;
            }
            spki.subject_public_key.as_bytes()?
        }
        Err(_) => &der,
    };
    let key = RsaPublicKeyRef::from_der(bytes).ok()?;
    let uint = |value: &[u8]| {
        let bits = u32::try_from(value.len()).ok()?.checked_mul(8)?;
        BoxedUint::from_be_slice(value, bits).ok()
    };
    PublicKey::new_with_size_limits(
        uint(key.modulus.as_bytes())?,
        uint(key.public_exponent.as_bytes())?,
        MODULUS_BITS,
    )
    .ok()
}

pub fn signature(secret_key: &str, body: &[u8]) -> Option<String> {
    signed(&private_key(secret_key)?, body)
}

pub fn verify_signature(public: &str, body: &[u8], header: &str) -> bool {
    public_key(public).is_some_and(|key| genuine(&key, body, header))
}

fn signed(key: &PrivateKey, body: &[u8]) -> Option<String> {
    key.pkcs1v15_sign::<Sha256>(body)
        .ok()
        .map(|signature| STANDARD.encode(signature))
}

fn genuine(key: &PublicKey, body: &[u8], header: &str) -> bool {
    let compact: String = header.chars().filter(|c| !c.is_whitespace()).collect();
    let Ok(raw) = BASE64.decode(compact.as_bytes()) else {
        return false;
    };
    key.pkcs1v15_verify::<Sha256>(body, &raw).is_ok()
}

pub(super) struct Keys {
    signer: PrivateKey,
    callback: PublicKey,
}

impl Keys {
    pub(super) fn parse(secret: &str, callback: &str) -> PaymentResult<Keys> {
        let signer = private_key(secret).ok_or_else(|| {
            PaymentError::NotConfigured(if public_key(secret).is_some() {
                "в поле «Секретный ключ» вставлен публичный ключ Antilopay".into()
            } else {
                "секретный ключ Antilopay не разобран: вставьте его целиком, он начинается с MII"
                    .into()
            })
        })?;
        let checker = public_key(callback).ok_or_else(|| {
            PaymentError::NotConfigured(if private_key(callback).is_some() {
                "в поле «Публичный ключ проекта» вставлен секретный ключ Antilopay".into()
            } else {
                "публичный ключ проекта Antilopay не разобран: вставьте его целиком".into()
            })
        })?;
        Ok(Keys {
            signer,
            callback: checker,
        })
    }

    pub(super) fn sign(&self, body: &[u8]) -> PaymentResult<String> {
        signed(&self.signer, body).ok_or_else(|| {
            PaymentError::NotConfigured(
                "секретным ключом Antilopay не удалось подписать запрос".into(),
            )
        })
    }

    pub(super) fn genuine(&self, body: &[u8], header: &str) -> bool {
        genuine(&self.callback, body, header)
    }
}
