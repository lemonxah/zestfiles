use aes::Aes128;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use cbc::{Decryptor, Encryptor};
use hkdf::Hkdf;
use num_bigint::BigUint;
use sha2::Sha256;
use std::fmt;
use zestfiles_core::{Error, Result};

pub const NAME: &str = "dh-ietf1024-sha256-aes128-cbc-pkcs7";
const SIZE: usize = 128;
const BLOCK: usize = 16;
const PRIME: &str = "\
    ffffffffffffffffc90fdaa22168c234c4c6628b80dc1cd129024e088a67cc74\
    020bbea63b139b22514a08798e3404ddef9519b3cd3a431b302b0a6df25f1437\
    4fe1356d6d51c245e485b576625e7ec6f44c42e9a637ed6b0bff5cb6f406b7ed\
    ee386bfb5a899fa5ae9f24117c4b1fe649286651ece65381ffffffffffffffff";

fn prime() -> BigUint {
    BigUint::parse_bytes(PRIME.as_bytes(), 16).unwrap_or_default()
}

fn random<const COUNT: usize>() -> Result<[u8; COUNT]> {
    let mut bytes = [0; COUNT];
    getrandom::fill(&mut bytes)
        .map_err(|_| Error::Invalid("The system has no random numbers".into()))?;
    Ok(bytes)
}

fn padded(number: &BigUint) -> Vec<u8> {
    let bytes = number.to_bytes_be();
    let mut full = vec![0; SIZE.saturating_sub(bytes.len())];
    full.extend(bytes);
    full
}

pub struct Exchange {
    private: BigUint,
    public: Vec<u8>,
}

impl Exchange {
    pub fn new() -> Result<Self> {
        Ok(Self::from_private(&random::<SIZE>()?))
    }

    fn from_private(bytes: &[u8]) -> Self {
        let prime = prime();
        let private = BigUint::from_bytes_be(bytes) % &prime;
        let public = padded(&BigUint::from(2u8).modpow(&private, &prime));
        Self { private, public }
    }

    pub fn public(&self) -> &[u8] {
        &self.public
    }

    pub fn key(&self, other: &[u8]) -> Option<Key> {
        let prime = prime();
        let other = BigUint::from_bytes_be(other);
        let one = BigUint::from(1u8);
        if other <= one || other >= &prime - &one {
            return None;
        }
        let common = padded(&other.modpow(&self.private, &prime));
        let mut key = [0; BLOCK];
        Hkdf::<Sha256>::new(None, &common)
            .expand(&[], &mut key)
            .ok()?;
        Some(Key(key))
    }
}

#[derive(Clone)]
pub struct Key([u8; BLOCK]);

impl fmt::Debug for Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Key")
    }
}

impl Key {
    pub fn encrypt(&self, text: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
        let start = random::<BLOCK>()?;
        let secret = Encryptor::<Aes128>::new(&self.0.into(), &start.into())
            .encrypt_padded_vec::<Pkcs7>(text);
        Ok((start.to_vec(), secret))
    }

    pub fn decrypt(&self, start: &[u8], secret: &[u8]) -> Option<Vec<u8>> {
        let start: [u8; BLOCK] = start.try_into().ok()?;
        Decryptor::<Aes128>::new(&self.0.into(), &start.into())
            .decrypt_padded_vec::<Pkcs7>(secret)
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_get_the_same_key() {
        let (one, other) = (Exchange::new().unwrap(), Exchange::new().unwrap());
        assert_ne!(one.public(), other.public());
        assert_eq!(one.public().len(), SIZE);
        let ours = one.key(other.public()).unwrap();
        let theirs = other.key(one.public()).unwrap();
        assert_eq!(ours.0, theirs.0);
        for text in ["", "p", "pass word ü 日本", &"x".repeat(250)] {
            let (start, secret) = ours.encrypt(text.as_bytes()).unwrap();
            assert_ne!(secret, text.as_bytes());
            assert_eq!(theirs.decrypt(&start, &secret).unwrap(), text.as_bytes());
        }
        let first = ours.encrypt(b"same").unwrap();
        assert_ne!(first, ours.encrypt(b"same").unwrap());
        let stranger = Exchange::new().unwrap();
        let wrong = stranger.key(one.public()).unwrap();
        assert_ne!(wrong.decrypt(&first.0, &first.1), Some(b"same".to_vec()));
    }

    #[test]
    fn the_key_and_the_text_match_another_implementation() {
        let one = Exchange::from_private(&[7; 128]);
        let other = Exchange::from_private(&[1, 2, 3, 4, 5]);
        let key = one.key(other.public()).unwrap();
        assert_eq!(hex(&key.0), "8912a35508a6bb0db8bc43246563bc94");
        assert_eq!(hex(&other.public()[..8]), "9a3a09a0aad21411");
        assert_eq!(
            key.decrypt(
                &[9; 16],
                &unhex("0dc75e08efa0b6ff94d148737304d5b6161b4654bd109b54eeeb33eb1fa412e2")
            )
            .unwrap(),
            b"correct horse battery"
        );
    }

    #[test]
    fn a_short_common_number_is_filled_up() {
        assert_eq!(padded(&BigUint::from(258u32))[..126], [0; 126]);
        assert_eq!(padded(&BigUint::from(258u32))[126..], [1, 2]);
        assert_eq!(padded(&prime()).len(), SIZE);
    }

    #[test]
    fn the_key_of_a_short_common_number_is_made_from_all_its_bytes() {
        let other = Exchange::from_private(&[3]);
        let (one, common) = (1..=u16::MAX)
            .map(|number| Exchange::from_private(&number.to_be_bytes()))
            .map(|one| {
                let common = BigUint::from_bytes_be(other.public()).modpow(&one.private, &prime());
                (one, common.to_bytes_be())
            })
            .find(|(_, common)| common.len() < SIZE)
            .unwrap();
        let mut full = [0; SIZE];
        full[SIZE - common.len()..].copy_from_slice(&common);
        let mut key = [0; BLOCK];
        Hkdf::<Sha256>::new(None, &full)
            .expand(&[], &mut key)
            .unwrap();
        assert_eq!(one.key(other.public()).unwrap().0, key);
    }

    #[test]
    fn weak_and_damaged_answers_are_refused() {
        let one = Exchange::new().unwrap();
        for number in [
            BigUint::from(0u8),
            BigUint::from(1u8),
            prime() - 1u8,
            prime(),
            prime() + 1u8,
        ] {
            assert!(one.key(&number.to_bytes_be()).is_none());
        }
        assert!(one.key(&[]).is_none());
        let key = one.key(Exchange::new().unwrap().public()).unwrap();
        assert_eq!(format!("{key:?}"), "Key");
        assert_eq!(key.decrypt(&[0; 15], &[0; 16]), None);
        assert_eq!(key.decrypt(&[0; 16], &[0; 15]), None);
        assert_eq!(key.decrypt(&[0; 16], &[]), None);
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn unhex(text: &str) -> Vec<u8> {
        text.as_bytes()
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    }
}
