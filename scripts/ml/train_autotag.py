"""자동 태깅(카테고리 분류) 학습 — 텍스트 다중 클래스 (D-136 Phase 3, F).

one-vs-rest: 클래스마다 이진 로지스틱을 학습하고, 추론 시 최고 점수 클래스를 고른다.
특징은 스팸과 동일한 문자 n-gram 해싱(features.py) → Rust MultiClassTextModel과 바이트 단위 동일.

실제 사용: data/autotag_dummy.csv를 사이트 게시판의 실제 카테고리 라벨로 교체 후 재학습.
"""
import csv
import json
import os

from features import DIM, NGRAM_MIN, NGRAM_MAX, hashed_text_features
from sgd import train_logreg, sigmoid

HERE = os.path.dirname(os.path.abspath(__file__))
DATA = os.path.join(HERE, "data", "autotag_dummy.csv")
OUT_DIR = os.path.abspath(os.path.join(HERE, "..", "..", "models"))
OUT = os.path.join(OUT_DIR, "autotag.json")


def load():
    with open(DATA, encoding="utf-8") as f:
        rows = [(r["label"], hashed_text_features(r["text"])) for r in csv.DictReader(f)]
    return rows


def split(rows, ratio=0.8):
    cut = int(len(rows) * ratio)
    return rows[:cut], rows[cut:]


def main():
    rows = load()
    labels = sorted({lab for lab, _ in rows})
    train, test = split(rows)
    print(f"[autotag] samples={len(rows)} classes={labels} train={len(train)} test={len(test)}")

    biases, weights = [], []
    for c in labels:
        samples = [(feats, 1 if lab == c else 0) for lab, feats in train]
        w, b = train_logreg(samples, DIM)
        biases.append(b)
        weights.append(w)

    # 다중 클래스 정확도(argmax) — held-out.
    correct = 0
    for lab, feats in test:
        scores = [sigmoid(biases[i] + sum(weights[i][j] * v for j, v in feats.items()))
                  for i in range(len(labels))]
        pred = labels[max(range(len(labels)), key=lambda i: scores[i])]
        correct += (pred == lab)
    print(f"[autotag] TEST accuracy={correct / max(1, len(test)):.3f}")

    os.makedirs(OUT_DIR, exist_ok=True)
    model = {
        "kind": "autotag",
        "featurizer": "text_multiclass",
        "dim": DIM,
        "ngram_min": NGRAM_MIN,
        "ngram_max": NGRAM_MAX,
        "labels": labels,
        "biases": biases,
        "weights": [[round(x, 6) for x in w] for w in weights],
    }
    with open(OUT, "w", encoding="utf-8") as f:
        json.dump(model, f)
    print(f"[autotag] wrote {OUT} ({os.path.getsize(OUT)} bytes)")


if __name__ == "__main__":
    main()
