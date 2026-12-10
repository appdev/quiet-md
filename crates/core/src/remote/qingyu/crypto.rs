//! 轻羽云同步加解密与分块：与轻羽（MiaoYanEditor / mdsync v1/v2/v3 blob 及 qingyu-key.json v1/v2）100% 字节级兼容。

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use md5::{Digest as Md5Digest, Md5};
use ring::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM},
    hkdf, hmac, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::{
    io::{Read, Write},
    num::NonZeroU32,
};
use unicode_normalization::UnicodeNormalization;

pub const KEY_FILE_PATH: &str = "qingyu-key.json";
pub const REMOTE_MANIFEST_KEY: &str = "manifest.json.enc";
pub const PBKDF2_ITERATIONS: u32 = 600_000;
pub const CHUNK_THRESHOLD: usize = 256 * 1024;
const CHUNK_IDS_INFO: &[u8] = b"mdsync/chunks/ids/v1";
const INVALID_ENVELOPE: &str = "远端同步密钥文件格式无效";

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex_lower(&digest)
}

pub fn md5_base64(bytes: &[u8]) -> String {
    let digest = Md5::digest(bytes);
    BASE64.encode(digest)
}

pub fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub fn random_bytes<const N: usize>() -> Result<[u8; N], String> {
    let rng = SystemRandom::new();
    let mut buf = [0u8; N];
    rng.fill(&mut buf).map_err(|_| "随机数生成失败".to_owned())?;
    Ok(buf)
}

#[derive(Clone)]
pub struct SyncKey {
    raw: [u8; 32],
    chunk_ids_key: [u8; 32],
}

impl SyncKey {
    pub fn from_raw(raw: [u8; 32]) -> Result<Self, String> {
        let salt = hkdf::Salt::new(hkdf::HKDF_SHA256, &[]);
        let prk = salt.extract(&raw);
        let okm = prk
            .expand(&[CHUNK_IDS_INFO], HkdfLen32)
            .map_err(|_| "派生分块密钥失败".to_owned())?;
        let mut chunk_ids_key = [0u8; 32];
        okm.fill(&mut chunk_ids_key)
            .map_err(|_| "派生分块密钥失败".to_owned())?;
        Ok(Self { raw, chunk_ids_key })
    }

    pub fn raw(&self) -> &[u8; 32] {
        &self.raw
    }

    pub fn key_id(&self) -> String {
        sha256_hex(&self.raw)
    }

    pub fn chunk_id(&self, chunk_plaintext: &[u8]) -> String {
        let key = hmac::Key::new(hmac::HMAC_SHA256, &self.chunk_ids_key);
        let tag = hmac::sign(&key, chunk_plaintext);
        hex_lower(tag.as_ref())
    }

    fn aead_key(&self) -> Result<LessSafeKey, String> {
        let unbound = UnboundKey::new(&AES_256_GCM, &self.raw)
            .map_err(|_| "AES 密钥初始化失败".to_owned())?;
        Ok(LessSafeKey::new(unbound))
    }

    pub fn encrypt_v1(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        self.encrypt_version(plaintext, 1)
    }

    fn encrypt_version(&self, plaintext: &[u8], version: u8) -> Result<Vec<u8>, String> {
        let iv = random_bytes::<12>()?;
        let key = self.aead_key()?;
        let aad_bytes: &[u8] = if version == 1 { &[] } else { &[version] };
        let mut in_out = plaintext.to_vec();
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(iv),
            Aad::from(aad_bytes),
            &mut in_out,
        )
        .map_err(|_| "加密数据失败".to_owned())?;
        let mut out = Vec::with_capacity(1 + 12 + in_out.len());
        out.push(version);
        out.extend_from_slice(&iv);
        out.extend_from_slice(&in_out);
        Ok(out)
    }

    fn decrypt_version(&self, blob: &[u8], allowed: &[u8]) -> Result<(u8, Vec<u8>), String> {
        if blob.len() < 29 {
            return Err("远端加密对象过短".into());
        }
        let version = blob[0];
        if !allowed.contains(&version) {
            return Err(format!("不支持的加密对象版本：{version}"));
        }
        let iv: [u8; 12] = blob[1..13].try_into().unwrap();
        let aad_bytes: &[u8] = if version == 1 { &[] } else { &[version] };
        let key = self.aead_key()?;
        let mut in_out = blob[13..].to_vec();
        let plain = key
            .open_in_place(
                Nonce::assume_unique_for_key(iv),
                Aad::from(aad_bytes),
                &mut in_out,
            )
            .map_err(|_| "远端对象解密失败，密钥可能不匹配或文件已损坏".to_owned())?;
        Ok((version, plain.to_vec()))
    }

    /// 加密普通对象/清单：大于阈值且 gzip + 4096 对齐后更小时用 v2，否则用 v1。
    pub fn encrypt_blob(&self, plaintext: &[u8], compress_threshold: usize) -> Result<Vec<u8>, String> {
        if plaintext.len() >= compress_threshold
            && let Ok(compressed) = gzip_compress(plaintext)
            && padded_len(compressed.len()) < plaintext.len()
        {
            return self.encrypt_version(&pad_compressed(&compressed), 2);
        }
        self.encrypt_v1(plaintext)
    }

    pub fn encrypt_object(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        self.encrypt_blob(plaintext, 4096)
    }

    pub fn encrypt_manifest<T: Serialize>(&self, value: &T) -> Result<Vec<u8>, String> {
        let json = serde_json::to_vec(value).map_err(|e| e.to_string())?;
        self.encrypt_blob(&json, 16_384)
    }

    pub fn decrypt_blob(&self, blob: &[u8]) -> Result<Vec<u8>, String> {
        let (version, plain) = self.decrypt_version(blob, &[1, 2])?;
        if version == 2 {
            gzip_decompress(unpad_compressed(&plain)?)
        } else {
            Ok(plain)
        }
    }

    /// v3 描述型对象（用于 recipes/{hash}）：u32_le(header.len) || header_json || payload -> gzip -> pad4096 -> AES-GCM(aad=[3])。
    pub fn encrypt_described<H: Serialize>(
        &self,
        header: &H,
        payload: &[u8],
    ) -> Result<Vec<u8>, String> {
        let header_bytes = serde_json::to_vec(header).map_err(|e| e.to_string())?;
        let mut framed = Vec::with_capacity(4 + header_bytes.len() + payload.len());
        framed.extend_from_slice(&(header_bytes.len() as u32).to_le_bytes());
        framed.extend_from_slice(&header_bytes);
        framed.extend_from_slice(payload);
        let compressed = gzip_compress(&framed)?;
        self.encrypt_version(&pad_compressed(&compressed), 3)
    }

    pub fn decrypt_described(&self, blob: &[u8]) -> Result<(serde_json::Value, Vec<u8>), String> {
        let (_, plain) = self.decrypt_version(blob, &[3])?;
        let framed = gzip_decompress(unpad_compressed(&plain)?)?;
        if framed.len() < 4 {
            return Err("描述型对象过短".into());
        }
        let header_len = u32::from_le_bytes(framed[0..4].try_into().unwrap()) as usize;
        let end = 4 + header_len;
        if end > framed.len() {
            return Err("描述型对象被截断".into());
        }
        let header: serde_json::Value =
            serde_json::from_slice(&framed[4..end]).map_err(|_| "描述型对象头部无效".to_owned())?;
        Ok((header, framed[end..].to_vec()))
    }
}

struct HkdfLen32;
impl hkdf::KeyType for HkdfLen32 {
    fn len(&self) -> usize {
        32
    }
}

fn padded_len(compressed_len: usize) -> usize {
    (4 + compressed_len).div_ceil(4096) * 4096
}

fn pad_compressed(compressed: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; padded_len(compressed.len())];
    out[0..4].copy_from_slice(&(compressed.len() as u32).to_le_bytes());
    out[4..4 + compressed.len()].copy_from_slice(compressed);
    out
}

fn unpad_compressed(data: &[u8]) -> Result<&[u8], String> {
    if data.len() < 4 {
        return Err("压缩对象过短".into());
    }
    let len = u32::from_le_bytes(data[0..4].try_into().unwrap()) as usize;
    let end = 4 + len;
    if end > data.len() {
        return Err("压缩对象被截断".into());
    }
    Ok(&data[4..end])
}

fn gzip_compress(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(data)
        .map_err(|e| format!("压缩失败：{e}"))?;
    encoder.finish().map_err(|e| format!("压缩失败：{e}"))
}

fn gzip_decompress(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut decoder = GzDecoder::new(data);
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .map_err(|e| format!("解压失败：{e}"))?;
    Ok(out)
}

/// FastCDC 分块（与 mdsync `Sr(28004)` gear 表和参数完全一致）。
pub fn fastcdc_chunks(data: &[u8]) -> Vec<&[u8]> {
    static GEAR: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let gear = GEAR.get_or_init(|| {
        let mut table = [0u32; 256];
        let mut n = 28004u32;
        for slot in &mut table {
            n = n.wrapping_add(1_831_565_813);
            let mut o = (n ^ (n >> 15)).wrapping_mul(n | 1);
            o = o.wrapping_add((o ^ (o >> 7)).wrapping_mul(o | 61)) ^ o;
            *slot = o ^ (o >> 14);
        }
        table
    });

    let (min_sz, avg_sz, max_sz, avg_log2) = if data.len() > 16 * 1024 * 1024 {
        (256 * 1024, 1024 * 1024, 4096 * 1024, 20u32)
    } else {
        (16 * 1024, 64 * 1024, 256 * 1024, 16u32)
    };
    let mask_s = u32::MAX << (32 - (avg_log2 + 2));
    let mask_l = u32::MAX << (32 - (avg_log2 - 2));

    let mut chunks = Vec::new();
    let mut start = 0usize;
    while start < data.len() {
        let end = (start + max_sz).min(data.len());
        let cut = if end - start <= min_sz {
            end
        } else {
            let mid = (start + avg_sz).min(end);
            let mut fp = 0u32;
            let mut pos = start + min_sz;
            let mut found = None;
            while pos < mid {
                fp = (fp << 1).wrapping_add(gear[data[pos] as usize]);
                if (fp & mask_s) == 0 {
                    found = Some(pos + 1);
                    break;
                }
                pos += 1;
            }
            if found.is_none() {
                while pos < end {
                    fp = (fp << 1).wrapping_add(gear[data[pos] as usize]);
                    if (fp & mask_l) == 0 {
                        found = Some(pos + 1);
                        break;
                    }
                    pos += 1;
                }
            }
            found.unwrap_or(end)
        };
        chunks.push(&data[start..cut]);
        start = cut;
    }
    chunks
}

// ---------- qingyu-key.json (v1 & v2) ----------

#[derive(Debug, Clone)]
pub enum KeyEnvelope {
    V1Bucket {
        raw: [u8; 32],
    },
    V2Password {
        key_id: String,
        salt: [u8; 16],
        nonce: [u8; 12],
        wrapped: [u8; 48],
        normalization: Option<String>,
    },
}

#[derive(Deserialize)]
struct RawKeyEnvelope {
    version: u8,
    protection: Option<String>,
    key: Option<String>,
    #[serde(rename = "keyId")]
    key_id: Option<String>,
    kdf: Option<RawKdf>,
    nonce: Option<String>,
    wrapped: Option<String>,
}

#[derive(Deserialize)]
struct RawKdf {
    name: String,
    iterations: u32,
    salt: String,
    normalization: Option<String>,
}

fn decode_exact_b64<const N: usize>(value: &str) -> Result<[u8; N], String> {
    let expected_len = N.div_ceil(3) * 4;
    if value.len() != expected_len {
        return Err(INVALID_ENVELOPE.into());
    }
    let decoded = BASE64
        .decode(value.as_bytes())
        .map_err(|_| INVALID_ENVELOPE.to_owned())?;
    if decoded.len() != N || BASE64.encode(&decoded) != value {
        return Err(INVALID_ENVELOPE.into());
    }
    let mut out = [0u8; N];
    out.copy_from_slice(&decoded);
    Ok(out)
}

pub fn decode_cached_key(b64: &str) -> Result<[u8; 32], String> {
    decode_exact_b64::<32>(b64)
}

pub fn encode_cached_key(raw: &[u8; 32]) -> String {
    BASE64.encode(raw)
}

pub fn parse_key_envelope(bytes: &[u8]) -> Result<KeyEnvelope, String> {
    if bytes.len() > 4096 {
        return Err(INVALID_ENVELOPE.into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| INVALID_ENVELOPE.to_owned())?;
    let parsed: RawKeyEnvelope =
        serde_json::from_str(text).map_err(|_| INVALID_ENVELOPE.to_owned())?;
    match parsed.version {
        1 => {
            if parsed.protection.as_deref() != Some("bucket-permissions") {
                return Err(INVALID_ENVELOPE.into());
            }
            let key_b64 = parsed.key.as_deref().ok_or(INVALID_ENVELOPE)?;
            let raw = decode_exact_b64::<32>(key_b64)?;
            Ok(KeyEnvelope::V1Bucket { raw })
        }
        2 => {
            if parsed.protection.as_deref() != Some("password") {
                return Err(INVALID_ENVELOPE.into());
            }
            let key_id = parsed.key_id.ok_or(INVALID_ENVELOPE)?;
            if key_id.len() != 64 || !key_id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            {
                return Err(INVALID_ENVELOPE.into());
            }
            let kdf = parsed.kdf.ok_or(INVALID_ENVELOPE)?;
            if kdf.name != "PBKDF2-SHA256" || kdf.iterations != PBKDF2_ITERATIONS {
                return Err(INVALID_ENVELOPE.into());
            }
            if let Some(ref norm) = kdf.normalization
                && norm != "NFC"
            {
                return Err(INVALID_ENVELOPE.into());
            }
            let salt = decode_exact_b64::<16>(&kdf.salt)?;
            let nonce = decode_exact_b64::<12>(parsed.nonce.as_deref().ok_or(INVALID_ENVELOPE)?)?;
            let wrapped =
                decode_exact_b64::<48>(parsed.wrapped.as_deref().ok_or(INVALID_ENVELOPE)?)?;
            Ok(KeyEnvelope::V2Password {
                key_id,
                salt,
                nonce,
                wrapped,
                normalization: kdf.normalization,
            })
        }
        _ => Err(INVALID_ENVELOPE.into()),
    }
}

fn password_envelope_aad(repository: &str, key_id: &str, normalization: Option<&str>) -> Vec<u8> {
    let value = match normalization {
        Some(norm) => serde_json::json!([KEY_FILE_PATH, 2, repository, key_id, norm]),
        None => serde_json::json!([KEY_FILE_PATH, 2, repository, key_id]),
    };
    serde_json::to_vec(&value).unwrap()
}

fn derive_kek(password: &[u8], salt: &[u8; 16]) -> [u8; 32] {
    let mut kek = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(PBKDF2_ITERATIONS).unwrap(),
        salt,
        password,
        &mut kek,
    );
    kek
}

pub fn unwrap_v2_key(
    key_id: &str,
    salt: &[u8; 16],
    nonce: &[u8; 12],
    wrapped: &[u8; 48],
    normalization: Option<&str>,
    repository: &str,
    password: &str,
) -> Result<[u8; 32], String> {
    let normalized = match normalization {
        Some("NFC") => password.nfc().collect::<String>(),
        _ => password.to_owned(),
    };
    if normalized.is_empty() {
        return Err("请输入数据仓库密钥".into());
    }
    let kek = derive_kek(normalized.as_bytes(), salt);
    let aad = password_envelope_aad(repository, key_id, normalization);
    let unbound =
        UnboundKey::new(&AES_256_GCM, &kek).map_err(|_| "AES 密钥初始化失败".to_owned())?;
    let key = LessSafeKey::new(unbound);
    let mut in_out = wrapped.to_vec();
    let plain = key
        .open_in_place(Nonce::assume_unique_for_key(*nonce), Aad::from(&aad), &mut in_out)
        .map_err(|_| "数据仓库密钥错误或密钥文件已损坏".to_owned())?;
    if plain.len() != 32 || sha256_hex(plain) != key_id {
        return Err(INVALID_ENVELOPE.into());
    }
    let mut raw = [0u8; 32];
    raw.copy_from_slice(plain);
    Ok(raw)
}

pub fn wrap_v2_key(raw: &[u8; 32], repository: &str, password: &str) -> Result<Vec<u8>, String> {
    let normalized: String = password.nfc().collect();
    if normalized.is_empty() {
        return Err("请输入数据仓库密钥".into());
    }
    let key_id = sha256_hex(raw);
    let salt = random_bytes::<16>()?;
    let nonce = random_bytes::<12>()?;
    let kek = derive_kek(normalized.as_bytes(), &salt);
    let aad = password_envelope_aad(repository, &key_id, Some("NFC"));
    let unbound =
        UnboundKey::new(&AES_256_GCM, &kek).map_err(|_| "AES 密钥初始化失败".to_owned())?;
    let key = LessSafeKey::new(unbound);
    let mut in_out = raw.to_vec();
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce),
        Aad::from(&aad),
        &mut in_out,
    )
    .map_err(|_| "加密数据仓库密钥失败".to_owned())?;
    let body = serde_json::json!({
        "version": 2,
        "protection": "password",
        "keyId": key_id,
        "kdf": {
            "name": "PBKDF2-SHA256",
            "iterations": PBKDF2_ITERATIONS,
            "salt": BASE64.encode(salt),
            "normalization": "NFC",
        },
        "nonce": BASE64.encode(nonce),
        "wrapped": BASE64.encode(&in_out),
    });
    serde_json::to_vec(&body).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blob_v1_v2_v3_and_v2_password_envelope_roundtrip() {
        let raw = [0x42u8; 32];
        let key = SyncKey::from_raw(raw).unwrap();

        let small = b"hello qingyu";
        let enc_small = key.encrypt_object(small).unwrap();
        assert_eq!(enc_small[0], 1);
        assert_eq!(key.decrypt_blob(&enc_small).unwrap(), small);

        let large = vec![b'a'; 20_000];
        let enc_large = key.encrypt_object(&large).unwrap();
        assert_eq!(enc_large[0], 2);
        assert_eq!(key.decrypt_blob(&enc_large).unwrap(), large);

        let header = serde_json::json!({ "chunks": [["abc", 10]] });
        let enc_v3 = key.encrypt_described(&header, b"payload").unwrap();
        assert_eq!(enc_v3[0], 3);
        let (h, p) = key.decrypt_described(&enc_v3).unwrap();
        assert_eq!(h, header);
        assert_eq!(p, b"payload");

        let wrapped = wrap_v2_key(&raw, "space-test", "my-secret-pass").unwrap();
        match parse_key_envelope(&wrapped).unwrap() {
            KeyEnvelope::V2Password { key_id, salt, nonce, wrapped, normalization } => {
                let unwrapped = unwrap_v2_key(
                    &key_id,
                    &salt,
                    &nonce,
                    &wrapped,
                    normalization.as_deref(),
                    "space-test",
                    "my-secret-pass",
                )
                .unwrap();
                assert_eq!(unwrapped, raw);
            }
            _ => panic!("expected v2 envelope"),
        }
    }
}
