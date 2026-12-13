use crate::error::{Error, Result};

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub(super) fn sha256(data: &[u8]) -> [u8; 32] {
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let pad_len = (data.len() + 9 + 63) & !63;
    let mut buf = vec![0u8; pad_len];
    buf[..data.len()].copy_from_slice(data);
    buf[data.len()] = 0x80;
    buf[pad_len - 8..].copy_from_slice(&bit_len.to_be_bytes());

    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut w = [0u32; 64];

    for chunk in buf.as_chunks::<64>().0 {
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(delta);
        }
    }

    let mut out = [0u8; 32];
    for (chunk, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub(super) fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub(super) fn sha256_hex(data: &[u8]) -> String {
    to_hex(&sha256(data))
}

pub(super) fn hmac_sha256_hex(key: &[u8], message: &[u8]) -> String {
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        let hashed = sha256(key);
        key_block[..32].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut inner = Vec::with_capacity(64 + message.len());
    for &b in &key_block {
        inner.push(b ^ 0x36);
    }
    inner.extend_from_slice(message);
    let inner_hash = sha256(&inner);

    let mut outer = [0u8; 96];
    for (slot, &b) in outer[..64].iter_mut().zip(&key_block) {
        *slot = b ^ 0x5c;
    }
    outer[64..].copy_from_slice(&inner_hash);
    to_hex(&sha256(&outer))
}

pub(super) fn base36(mut n: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".to_owned();
    }
    let mut buf = Vec::new();
    while n > 0 {
        buf.push(DIGITS[(n % 36) as usize]);
        n /= 36;
    }
    buf.reverse();
    String::from_utf8(buf).unwrap_or_default()
}

pub(super) fn solve_challenge(
    seed: &str,
    csrf_token: &str,
    difficulty: usize,
) -> Result<(String, String)> {
    let target = "0".repeat(difficulty);
    let prefix = format!("{seed}:{csrf_token}:");
    let mut candidate = String::with_capacity(prefix.len() + 8);
    for n in 0..500_000u64 {
        let nonce = base36(n);
        candidate.clear();
        candidate.push_str(&prefix);
        candidate.push_str(&nonce);
        let hash = sha256_hex(candidate.as_bytes());
        if hash.starts_with(&target) {
            return Ok((nonce, hash));
        }
    }
    Err(Error::InvalidInput("Attestation challenge exceeded limit"))
}

pub(super) fn canonical_body_hash(fields: &[(String, String)]) -> String {
    let mut sorted: Vec<(&str, &str)> = fields
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));

    let mut canonical = String::new();
    for (index, (k, v)) in sorted.iter().enumerate() {
        if index > 0 {
            canonical.push('\x1e');
        }
        canonical.push_str(k);
        canonical.push('\x1f');
        let normalized = v.replace("\r\n", "\n").replace('\r', "\n");
        canonical.push_str(&normalized);
    }
    sha256_hex(canonical.as_bytes())
}

pub(super) fn random_nonce() -> String {
    let bytes = uuid::Uuid::new_v4();
    to_hex(&bytes.as_bytes()[..12])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_and_hmac_match_standard_vectors() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hmac_sha256_hex(b"key", b"The quick brown fox jumps over the lazy dog"),
            "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
        );
    }

    #[test]
    fn solves_real_seed_challenge_with_leading_zeros() {
        let (nonce, proof) = solve_challenge(
            "8efbaa2310e47fb91f6f554dcb1e09a2",
            "6d93f228b3a15e813a62ff0672671839e8cd4e0c6d5ac35f1fbca68dbfcff71b",
            3,
        )
        .unwrap();
        assert!(proof.starts_with("000"));
        let verify = sha256_hex(
            format!(
                "8efbaa2310e47fb91f6f554dcb1e09a2:6d93f228b3a15e813a62ff0672671839e8cd4e0c6d5ac35f1fbca68dbfcff71b:{nonce}"
            )
            .as_bytes(),
        );
        assert_eq!(verify, proof);
    }

    #[test]
    fn canonical_body_hash_sorts_keys_and_normalizes_newlines() {
        let a = canonical_body_hash(&[
            ("b".into(), "line1\r\nline2".into()),
            ("a".into(), "val".into()),
        ]);
        let b = canonical_body_hash(&[
            ("a".into(), "val".into()),
            ("b".into(), "line1\nline2".into()),
        ]);
        assert_eq!(a, b);
    }
}
