"""가입 위험(어뷰저) 분류기 학습 (D-136 Phase 3, 표 계열).

data/signup_dummy.csv → 표준화(mean/std) → 로지스틱 회귀 → models/signup_risk.json.
표 특징은 스케일 차이가 크므로 표준화한다. Rust 추론도 같은 mean/std를 써야 하니 모델에 싣는다.
GBDT가 표 형태의 정석이나(계획서), 레퍼런스는 텍스트와 동일한 선형모델 메커니즘으로 통일해 단순화.
"""
import csv
import json
import os

from sgd import train_logreg, evaluate

HERE = os.path.dirname(os.path.abspath(__file__))
DATA = os.path.join(HERE, "data", "signup_dummy.csv")
OUT_DIR = os.path.abspath(os.path.join(HERE, "..", "..", "models"))
OUT = os.path.join(OUT_DIR, "signup_risk.json")
THRESHOLD = 0.5


def load():
    with open(DATA, encoding="utf-8") as f:
        reader = csv.DictReader(f)
        names = [c for c in reader.fieldnames if c != "label"]
        raw = []
        for r in reader:
            raw.append(([float(r[c]) for c in names], 1 if r["label"] == "1" else 0))
    return names, raw


def standardize(raw, names):
    m = len(names)
    means = [0.0] * m
    for x, _ in raw:
        for i in range(m):
            means[i] += x[i]
    means = [v / len(raw) for v in means]
    stds = [0.0] * m
    for x, _ in raw:
        for i in range(m):
            stds[i] += (x[i] - means[i]) ** 2
    stds = [(v / len(raw)) ** 0.5 or 1.0 for v in stds]  # 0 분산은 1로(나눗셈 보호)
    samples = []
    for x, y in raw:
        feats = {i: (x[i] - means[i]) / stds[i] for i in range(m)}
        samples.append((feats, y))
    return samples, means, stds


def split(rows, ratio=0.8):
    cut = int(len(rows) * ratio)
    return rows[:cut], rows[cut:]


def main():
    names, raw = load()
    samples, means, stds = standardize(raw, names)
    train, test = split(samples)
    print(f"[train_signup] samples={len(samples)} train={len(train)} test={len(test)} features={names}")
    w, b = train_logreg(train, len(names))

    tr = evaluate(train, w, b, THRESHOLD)
    te = evaluate(test, w, b, THRESHOLD)
    print(f"[train_signup] TRAIN acc={tr['accuracy']:.3f} f1={tr['f1']:.3f}")
    print(f"[train_signup] TEST  acc={te['accuracy']:.3f} prec={te['precision']:.3f} "
          f"rec={te['recall']:.3f} f1={te['f1']:.3f} (tp={te['tp']} fp={te['fp']} tn={te['tn']} fn={te['fn']})")

    os.makedirs(OUT_DIR, exist_ok=True)
    model = {
        "kind": "signup_risk",
        "featurizer": "tabular",
        "feature_names": names,
        "means": [round(v, 6) for v in means],
        "stds": [round(v, 6) for v in stds],
        "bias": b,
        "threshold": THRESHOLD,
        "weights": [round(x, 6) for x in w],
    }
    with open(OUT, "w", encoding="utf-8") as f:
        json.dump(model, f)
    print(f"[train_signup] wrote {OUT} ({os.path.getsize(OUT)} bytes)")


if __name__ == "__main__":
    main()
