"""스팸 텍스트 분류기 학습 (D-136 Phase 3, 텍스트 계열).

data/spam_dummy.csv → 문자 n-gram 해싱 → 로지스틱 회귀 → models/spam.json.
학습/검증 분리 후 held-out 정확도를 출력한다(= 사용자 요청 "학습 테스트").
실데이터로 바꾸려면 CSV를 moderation_events 추출본으로 교체하면 된다(README 참고).
"""
import csv
import json
import os

from features import DIM, NGRAM_MIN, NGRAM_MAX, hashed_text_features
from sgd import train_logreg, evaluate

HERE = os.path.dirname(os.path.abspath(__file__))
DATA = os.path.join(HERE, "data", "spam_dummy.csv")
OUT_DIR = os.path.abspath(os.path.join(HERE, "..", "..", "models"))
OUT = os.path.join(OUT_DIR, "spam.json")
THRESHOLD = 0.5


def load():
    rows = []
    with open(DATA, encoding="utf-8") as f:
        for r in csv.DictReader(f):
            y = 1 if r["label"] == "spam" else 0
            rows.append((hashed_text_features(r["text"]), y))
    return rows


def split(rows, ratio=0.8):
    cut = int(len(rows) * ratio)
    return rows[:cut], rows[cut:]


def main():
    rows = load()
    train, test = split(rows)
    print(f"[train_spam] samples={len(rows)} train={len(train)} test={len(test)} dim={DIM}")
    w, b = train_logreg(train, DIM)

    tr = evaluate(train, w, b, THRESHOLD)
    te = evaluate(test, w, b, THRESHOLD)
    print(f"[train_spam] TRAIN acc={tr['accuracy']:.3f} f1={tr['f1']:.3f}")
    print(f"[train_spam] TEST  acc={te['accuracy']:.3f} prec={te['precision']:.3f} "
          f"rec={te['recall']:.3f} f1={te['f1']:.3f} (tp={te['tp']} fp={te['fp']} tn={te['tn']} fn={te['fn']})")

    os.makedirs(OUT_DIR, exist_ok=True)
    model = {
        "kind": "spam",
        "featurizer": "text",
        "dim": DIM,
        "ngram_min": NGRAM_MIN,
        "ngram_max": NGRAM_MAX,
        "bias": b,
        "threshold": THRESHOLD,
        "weights": [round(x, 6) for x in w],
    }
    with open(OUT, "w", encoding="utf-8") as f:
        json.dump(model, f)
    print(f"[train_spam] wrote {OUT} ({os.path.getsize(OUT)} bytes)")


if __name__ == "__main__":
    main()
