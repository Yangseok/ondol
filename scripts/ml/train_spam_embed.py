"""스팸 텍스트 분류기 학습 — 임베딩 경로 (D-136 Phase 3, 방식 선택 'embedding').

해싱(train_spam.py) 대신 **의미 임베딩** 위에 로지스틱 회귀를 얹는다. 뜻 기반이라 해싱보다 정확하지만
임베딩 엔드포인트(로컬 ollama 또는 API)가 필요하다. Rust 추론은 ai::embed로 같은 모델을 호출해 벡터를 얻은 뒤
models/spam_embed.json의 계수와 내적한다(LinearModel::score_vector, featurizer="embedding").

전제: OpenAI 호환 /embeddings 엔드포인트. 환경변수로 지정:
  EMBED_BASE_URL (예: http://localhost:11434/v1)   EMBED_MODEL (예: nomic-embed-text)   EMBED_KEY (API면 키, 로컬이면 빈값)

사용:
  EMBED_BASE_URL=http://localhost:11434/v1 EMBED_MODEL=nomic-embed-text python3 train_spam_embed.py
  (관리자 ▸ AI 모델에서 embedder 프리셋을 같은 base_url/model로 배정해야 Rust 추론이 일치한다)
"""
import csv
import json
import os
import urllib.request

from sgd import train_logreg, evaluate

HERE = os.path.dirname(os.path.abspath(__file__))
DATA = os.path.join(HERE, "data", "spam_dummy.csv")
OUT_DIR = os.path.abspath(os.path.join(HERE, "..", "..", "models"))
OUT = os.path.join(OUT_DIR, "spam_embed.json")
THRESHOLD = 0.5

BASE_URL = os.environ.get("EMBED_BASE_URL", "http://localhost:11434/v1").rstrip("/")
MODEL = os.environ.get("EMBED_MODEL", "nomic-embed-text")
KEY = os.environ.get("EMBED_KEY", "")


def embed(text: str) -> list:
    """OpenAI 호환 /embeddings 호출 → 벡터. Rust `ai::embed`와 동일 엔드포인트/포맷."""
    body = json.dumps({"model": MODEL, "input": text}).encode("utf-8")
    req = urllib.request.Request(f"{BASE_URL}/embeddings", data=body, method="POST")
    req.add_header("content-type", "application/json")
    req.add_header("authorization", f"Bearer {KEY}")
    with urllib.request.urlopen(req, timeout=60) as resp:
        payload = json.load(resp)
    return payload["data"][0]["embedding"]


def load_and_embed():
    with open(DATA, encoding="utf-8") as f:
        rows = list(csv.DictReader(f))
    print(f"[train_spam_embed] {len(rows)} rows → 임베딩 호출({BASE_URL}, {MODEL})…")
    samples, dim = [], None
    for i, r in enumerate(rows):
        vec = embed(r["text"])
        if dim is None:
            dim = len(vec)
        y = 1 if r["label"] == "spam" else 0
        samples.append(({j: v for j, v in enumerate(vec)}, y))
        if (i + 1) % 100 == 0:
            print(f"  ...{i + 1}/{len(rows)}")
    return samples, dim


def split(rows, ratio=0.8):
    cut = int(len(rows) * ratio)
    return rows[:cut], rows[cut:]


def main():
    samples, dim = load_and_embed()
    train, test = split(samples)
    print(f"[train_spam_embed] dim={dim} train={len(train)} test={len(test)}")
    w, b = train_logreg(train, dim)

    tr = evaluate(train, w, b, THRESHOLD)
    te = evaluate(test, w, b, THRESHOLD)
    print(f"[train_spam_embed] TRAIN acc={tr['accuracy']:.3f} f1={tr['f1']:.3f}")
    print(f"[train_spam_embed] TEST  acc={te['accuracy']:.3f} prec={te['precision']:.3f} "
          f"rec={te['recall']:.3f} f1={te['f1']:.3f}")

    os.makedirs(OUT_DIR, exist_ok=True)
    model = {
        "kind": "spam",
        "featurizer": "embedding",
        "embed_model": MODEL,  # 참고용 — Rust는 embedder 프리셋을 쓰므로 여기 값과 동일해야 함
        "bias": b,
        "threshold": THRESHOLD,
        "weights": [round(x, 6) for x in w],
    }
    with open(OUT, "w", encoding="utf-8") as f:
        json.dump(model, f)
    print(f"[train_spam_embed] wrote {OUT} ({os.path.getsize(OUT)} bytes, dim={dim})")
    print("[train_spam_embed] 주의: 관리자 ▸ AI 모델에서 embedder를 같은 model로 배정해야 추론이 일치.")


if __name__ == "__main__":
    main()
