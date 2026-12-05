//! The Standard security handler (PDF 32000-1 §7.6): RC4 and AES-128 with the
//! MD5 key derivation (R2 to R4), and AES-256 (R5, R6). Only the empty user
//! password is tried.

use std::borrow::Cow;
use std::sync::Arc;

use aes::cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use md5::{Digest, Md5};
use sha2::{Sha256, Sha384, Sha512};

use crate::document::Document;
use crate::error::Error;
use crate::object::{Dict, Object, Stream};

const PASSWORD_PAD: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08,
    0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

const BLOCK: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    /// Identity: no encryption.
    None,
    Rc4,
    /// AES-128 CBC.
    AesV2,
    /// AES-256 CBC.
    AesV3,
}

#[derive(Debug, Clone)]
pub(crate) struct Encrypter {
    /// The file encryption key.
    key: Vec<u8>,
    /// The method for strings and streams.
    method: Method,
}

fn unsupported<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error::Encrypted(message.into()))
}

impl Document {
    pub(crate) fn setup_encryption(&self) -> Result<Option<Encrypter>, Error> {
        let Some(enc_obj) = self.trailer_get("Encrypt") else {
            return Ok(None);
        };
        let Some(enc_dict) = self.get_dict(Some(enc_obj)) else {
            return unsupported("/Encrypt is not a dictionary");
        };
        let filter = self.get_name(enc_dict.get("Filter"));
        if filter.as_ref().is_none_or(|f| f != "Standard") {
            return unsupported(format!(
                "unsupported security handler /{}",
                filter.unwrap_or_default()
            ));
        }
        let r = self.get_int(enc_dict.get("R")).unwrap_or(0);

        let id0 = self
            .get_array(self.trailer_get("ID"))
            .and_then(|id| self.string(id.first()))
            .unwrap_or_default();
        let o = self.string(enc_dict.get("O")).unwrap_or_default();
        let u = self.string(enc_dict.get("U")).unwrap_or_default();
        let p = self.get_int(enc_dict.get("P")).unwrap_or(0) as i32;

        match r {
            2..=4 => self
                .setup_rc4_or_aes(&enc_dict, r, &o, &u, p, &id0)
                .map(Some),
            5 | 6 => self.setup_aes_v3(&enc_dict, r, &u).map(Some),
            _ => unsupported(format!("unsupported /Encrypt R={r}")),
        }
    }

    fn string(&self, o: Option<&Object>) -> Option<Vec<u8>> {
        match self.resolve_opt(o)? {
            Object::String(s) => Some(s),
            _ => None,
        }
    }

    fn setup_rc4_or_aes(
        &self,
        enc_dict: &Dict,
        r: i64,
        o: &[u8],
        u: &[u8],
        p: i32,
        id0: &[u8],
    ) -> Result<Encrypter, Error> {
        // R2: 40 bits.
        let mut key_len = 5;
        if r >= 3 {
            if let Some(l) = self.get_int(enc_dict.get("Length")).filter(|&l| l > 0) {
                key_len = l / 8;
            }
        }
        if !(5..=16).contains(&key_len) {
            key_len = 5;
        }
        let mut key_len = key_len as usize;

        let encrypt_metadata = match self.resolve_opt(enc_dict.get("EncryptMetadata")) {
            Some(Object::Boolean(b)) => b,
            _ => true,
        };

        let mut method = Method::Rc4;
        if r >= 4 {
            method = self.stream_crypt_method(enc_dict)?;
            if method == Method::AesV2 {
                key_len = 16;
            }
        }

        let key = compute_key_r234(o, p, id0, r, key_len, encrypt_metadata);
        if !verify_user_key_r234(&key, u, r, id0) {
            return Err(Error::NeedsPassword);
        }
        Ok(Encrypter { key, method })
    }

    /// The crypt filter method that `/StmF` names.
    fn stream_crypt_method(&self, enc_dict: &Dict) -> Result<Method, Error> {
        let stm_f = self.get_name(enc_dict.get("StmF")).unwrap_or_default();
        if stm_f.as_bytes().is_empty() {
            return Ok(Method::Rc4);
        }
        if stm_f == "Identity" {
            return Ok(Method::None);
        }
        let Some(cf) = self.get_dict(enc_dict.get("CF")) else {
            return unsupported(format!("/CF missing for crypt filter \"{stm_f}\""));
        };
        let Some(fd) = self.get_dict(cf.get_name(&stm_f)) else {
            return unsupported(format!("crypt filter \"{stm_f}\" not found in /CF"));
        };
        let cfm = self.get_name(fd.get("CFM")).unwrap_or_default();
        match cfm.as_bytes() {
            b"V2" => Ok(Method::Rc4),
            b"AESV2" => Ok(Method::AesV2),
            b"AESV3" => Ok(Method::AesV3),
            b"Identity" | b"" => Ok(Method::None),
            _ => unsupported(format!("unsupported crypt filter method /{cfm}")),
        }
    }

    fn setup_aes_v3(&self, enc_dict: &Dict, r: i64, u: &[u8]) -> Result<Encrypter, Error> {
        let ue = self.string(enc_dict.get("UE")).unwrap_or_default();
        if u.len() < 48 || ue.len() < 32 {
            return unsupported("malformed AESV3 /U or /UE");
        }
        let (hash, validation_salt, key_salt) = (&u[0..32], &u[32..40], &u[40..48]);
        let password: &[u8] = &[];
        if hash_2b(password, validation_salt, r) != hash {
            return Err(Error::NeedsPassword);
        }
        let intermediate = hash_2b(password, key_salt, r);
        let Ok(cipher) = aes::Aes256::new_from_slice(&intermediate) else {
            return unsupported("AESV3 key derivation");
        };
        // CBC with a zero IV, no padding.
        let mut key = ue[..32].to_vec();
        cbc_decrypt(&cipher, &[0; BLOCK], &mut key);
        Ok(Encrypter {
            key,
            method: Method::AesV3,
        })
    }
}

/// Algorithm 2: the file encryption key from the empty (padded) password.
fn compute_key_r234(
    o: &[u8],
    p: i32,
    id0: &[u8],
    r: i64,
    key_len: usize,
    encrypt_metadata: bool,
) -> Vec<u8> {
    let mut h = Md5::new();
    h.update(PASSWORD_PAD);
    h.update(&o[..o.len().min(32)]);
    h.update((p as u32).to_le_bytes());
    h.update(id0);
    if r >= 4 && !encrypt_metadata {
        h.update([0xFF; 4]);
    }
    let mut sum = h.finalize();
    if r >= 3 {
        for _ in 0..50 {
            sum = Md5::digest(&sum[..key_len]);
        }
    }
    sum[..key_len].to_vec()
}

/// Algorithms 4 and 5: checks the key against `/U`.
fn verify_user_key_r234(key: &[u8], u: &[u8], r: i64, id0: &[u8]) -> bool {
    if r == 2 {
        return rc4(key, &PASSWORD_PAD) == u[..u.len().min(32)];
    }
    let mut h = Md5::new();
    h.update(PASSWORD_PAD);
    h.update(id0);
    let mut out = rc4(key, &h.finalize());
    for i in 1..=19u8 {
        let k: Vec<u8> = key.iter().map(|b| b ^ i).collect();
        out = rc4(&k, &out);
    }
    u.len() >= 16 && out[..16] == u[..16]
}

/// Algorithm 2.B (ISO 32000-2). For R5 it is one SHA-256.
fn hash_2b(password: &[u8], salt: &[u8], r: i64) -> Vec<u8> {
    let mut h = Sha256::new();
    h.update(password);
    h.update(salt);
    let mut k = h.finalize().to_vec();
    if r < 6 {
        return k;
    }
    let mut round = 0;
    loop {
        let mut e = [password, &k].concat().repeat(64);
        let Ok(cipher) = aes::Aes128::new_from_slice(&k[..16]) else {
            return k;
        };
        cbc_encrypt(&cipher, &k[16..32], &mut e);
        let sum: u32 = e[..16].iter().map(|&b| u32::from(b)).sum();
        k = match sum % 3 {
            0 => Sha256::digest(&e).to_vec(),
            1 => Sha384::digest(&e).to_vec(),
            _ => Sha512::digest(&e).to_vec(),
        };
        if round >= 63 && i64::from(e[e.len() - 1]) <= round - 32 {
            break;
        }
        round += 1;
    }
    k.truncate(32);
    k
}

impl Encrypter {
    /// Decrypts the bytes of a string or stream of the indirect object
    /// `(num, gen)`.
    pub fn decrypt<'a>(&self, num: i64, gen: i64, input: &'a [u8]) -> Cow<'a, [u8]> {
        if input.is_empty() {
            return Cow::Borrowed(input);
        }
        match self.method {
            Method::None => Cow::Borrowed(input),
            Method::Rc4 => Cow::Owned(rc4(&self.object_key(num, gen, false), input)),
            Method::AesV2 => aes_cbc_decrypt(&self.object_key(num, gen, true), input),
            Method::AesV3 => aes_cbc_decrypt(&self.key, input),
        }
    }

    /// Decrypts each string of an object tree and the raw bytes of a stream.
    pub fn decrypt_object(&self, o: Object, num: i64, gen: i64) -> Object {
        let dict = |d: &Dict| -> Arc<Dict> {
            Arc::new(
                d.iter()
                    .map(|(k, v)| (k.clone(), self.decrypt_object(v.clone(), num, gen)))
                    .collect(),
            )
        };
        match o {
            Object::String(s) => Object::String(self.decrypt(num, gen, &s).into_owned()),
            Object::Array(a) => Object::Array(Arc::new(
                a.iter()
                    .map(|e| self.decrypt_object(e.clone(), num, gen))
                    .collect(),
            )),
            Object::Dict(d) => Object::Dict(dict(&d)),
            Object::Stream(s) => Object::Stream(Arc::new(Stream {
                dict: dict(&s.dict),
                raw: self.decrypt(num, gen, &s.raw).into_owned(),
            })),
            other => other,
        }
    }

    /// Algorithm 1: the key of one object.
    fn object_key(&self, num: i64, gen: i64, aes_salt: bool) -> Vec<u8> {
        let mut h = Md5::new();
        h.update(&self.key);
        h.update([
            num as u8,
            (num >> 8) as u8,
            (num >> 16) as u8,
            gen as u8,
            (gen >> 8) as u8,
        ]);
        if aes_salt {
            h.update(b"sAlT");
        }
        h.finalize()[..(self.key.len() + 5).min(16)].to_vec()
    }
}

/// RC4. A key that is empty or longer than 256 bytes gives the data back
/// unchanged (Go `rc4.NewCipher` gives an error there).
fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    if key.is_empty() || key.len() > 256 {
        return data.to_vec();
    }
    let mut s: [u8; 256] = std::array::from_fn(|i| i as u8);
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
        s.swap(i, usize::from(j));
    }
    let (mut i, mut j) = (0u8, 0u8);
    data.iter()
        .map(|&b| {
            i = i.wrapping_add(1);
            j = j.wrapping_add(s[usize::from(i)]);
            s.swap(usize::from(i), usize::from(j));
            b ^ s[usize::from(s[usize::from(i)].wrapping_add(s[usize::from(j)]))]
        })
        .collect()
}

/// AES-CBC with the IV in the first block and PKCS#7 padding. Input that is
/// not well formed comes back as it is (less the IV block), as in Go.
fn aes_cbc_decrypt<'a>(key: &[u8], input: &'a [u8]) -> Cow<'a, [u8]> {
    if input.len() < BLOCK {
        return Cow::Borrowed(input);
    }
    let (iv, ct) = input.split_at(BLOCK);
    if ct.is_empty() || ct.len() % BLOCK != 0 {
        return Cow::Borrowed(ct);
    }
    let mut out = ct.to_vec();
    let ok = match key.len() {
        16 => aes::Aes128::new_from_slice(key)
            .map(|c| cbc_decrypt(&c, iv, &mut out))
            .is_ok(),
        24 => aes::Aes192::new_from_slice(key)
            .map(|c| cbc_decrypt(&c, iv, &mut out))
            .is_ok(),
        32 => aes::Aes256::new_from_slice(key)
            .map(|c| cbc_decrypt(&c, iv, &mut out))
            .is_ok(),
        _ => false,
    };
    if !ok {
        return Cow::Borrowed(ct);
    }
    let len = strip_pkcs7(&out);
    out.truncate(len);
    Cow::Owned(out)
}

/// The length of `b` with no PKCS#7 padding. Padding that is not valid stays.
fn strip_pkcs7(b: &[u8]) -> usize {
    let Some(&last) = b.last() else { return 0 };
    let pad = usize::from(last);
    if pad == 0 || pad > BLOCK || pad > b.len() || b[b.len() - pad..].iter().any(|&c| c != last) {
        return b.len();
    }
    b.len() - pad
}

/// CBC decryption in place. `data` is a multiple of the block size.
fn cbc_decrypt(cipher: &impl BlockCipherDecrypt, iv: &[u8], data: &mut [u8]) {
    let mut prev = [0u8; BLOCK];
    prev.copy_from_slice(iv);
    for block in data.chunks_exact_mut(BLOCK) {
        let ct: [u8; BLOCK] = block.try_into().expect("a block");
        cipher.decrypt_block(block.try_into().expect("a block"));
        for (b, p) in block.iter_mut().zip(prev) {
            *b ^= p;
        }
        prev = ct;
    }
}

/// CBC encryption in place. `data` is a multiple of the block size.
fn cbc_encrypt(cipher: &impl BlockCipherEncrypt, iv: &[u8], data: &mut [u8]) {
    let mut prev = [0u8; BLOCK];
    prev.copy_from_slice(iv);
    for block in data.chunks_exact_mut(BLOCK) {
        for (b, p) in block.iter_mut().zip(prev) {
            *b ^= p;
        }
        cipher.encrypt_block(block.try_into().expect("a block"));
        prev.copy_from_slice(block);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rc4_known_vector() {
        // RFC 6229 is long; this is the classic "Key"/"Plaintext" vector.
        assert_eq!(
            rc4(b"Key", b"Plaintext"),
            [0xBB, 0xF3, 0x16, 0xE8, 0xD9, 0x40, 0xAF, 0x0A, 0xD3]
        );
        assert_eq!(rc4(b"", b"abc"), b"abc");
    }

    #[test]
    fn cbc_round_trip_and_padding() {
        let key = [7u8; 16];
        let cipher = aes::Aes128::new_from_slice(&key).unwrap();
        let iv = [9u8; BLOCK];
        let mut data = *b"0123456789abcde\x01";
        cbc_encrypt(&cipher, &iv, &mut data);
        let input = [&iv[..], &data[..]].concat();
        assert_eq!(&*aes_cbc_decrypt(&key, &input), b"0123456789abcde");
        // Input that is not a block multiple comes back with no IV block.
        assert_eq!(&*aes_cbc_decrypt(&key, &input[..20]), &input[16..20]);
        assert_eq!(&*aes_cbc_decrypt(&key, b"short"), b"short");
        assert_eq!(
            strip_pkcs7(&[1, 2, 3, 0]),
            4,
            "a zero pad byte is not padding"
        );
        assert_eq!(strip_pkcs7(&[2, 2]), 0);
        assert_eq!(
            strip_pkcs7(&[1, 3, 3]),
            3,
            "pad bytes that do not agree stay"
        );
    }
}
