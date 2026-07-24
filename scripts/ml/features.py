"""공유 특징 추출 사양 — Rust 추론(domain/classify.rs)과 **바이트 단위로 동일**해야 한다 (D-136 Phase 3).

텍스트: 소문자화 → 문자 n-gram(3,4) → FNV-1a 64bit 해시 → dim 버킷 카운트.
FNV-1a는 Python·Rust에서 동일 결과를 내도록 상수/연산을 고정한다(부호없는 64bit 랩어라운드).
"""

# 이 값들이 바뀌면 Rust 쪽 상수(HASH_DIM/NGRAM_*)도 같이 바꾸고 모델을 재학습해야 한다.
DIM = 4096
NGRAM_MIN = 3
NGRAM_MAX = 4

_FNV_OFFSET = 0xCBF29CE484222325
_FNV_PRIME = 0x100000001B3
_MASK64 = 0xFFFFFFFFFFFFFFFF


def fnv1a_64(data: bytes) -> int:
    """FNV-1a 64bit. Rust: u64 xor + wrapping_mul(0x100000001b3)."""
    h = _FNV_OFFSET
    for b in data:
        h ^= b
        h = (h * _FNV_PRIME) & _MASK64
    return h


def hashed_text_features(text: str, dim: int = DIM,
                         ngram_min: int = NGRAM_MIN, ngram_max: int = NGRAM_MAX) -> dict:
    """텍스트 → {버킷: 카운트}. 소문자화 후 문자 n-gram을 UTF-8 바이트로 해싱."""
    chars = list(text.lower())
    feats: dict[int, float] = {}
    for n in range(ngram_min, ngram_max + 1):
        if len(chars) < n:
            continue
        for i in range(len(chars) - n + 1):
            gram = "".join(chars[i:i + n])
            bucket = fnv1a_64(gram.encode("utf-8")) % dim
            feats[bucket] = feats.get(bucket, 0.0) + 1.0
    return feats


if __name__ == "__main__":
    # 파리티 골든값 — Rust 테스트가 동일 문자열에 대해 같은 해시를 뱉는지 확인용.
    for s in ["", "spam", "비아그라", "hello world"]:
        print(f"{s!r} -> fnv1a={fnv1a_64(s.encode('utf-8'))} buckets={sorted(hashed_text_features(s).items())[:3]}")
