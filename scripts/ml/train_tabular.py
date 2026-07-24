"""표 형태 로지스틱 회귀 학습 (공용) — 가입위험·이상주문 등 (D-136 Phase 3).

data/<dataset>.csv(label + 명명 특징) → 표준화(mean/std) → 로지스틱 회귀 → models/<kind>.json.
표 특징은 스케일 차이가 크므로 표준화하고, Rust 추론도 같은 mean/std를 쓰도록 모델에 싣는다.
"""
import csv
import json
import os

from sgd import train_logreg, evaluate

HERE = os.path.dirname(os.path.abspath(__file__))
OUT_DIR = os.path.abspath(os.path.join(HERE, "..", "..", "models"))
THRESHOLD = 0.5


def _load(data_csv):
    with open(data_csv, encoding="utf-8") as f:
        reader = csv.DictReader(f)
        names = [c for c in reader.fieldnames if c != "label"]
        raw = [([float(r[c]) for c in names], 1 if r["label"] == "1" else 0) for r in reader]
    return names, raw


def _standardize(raw, names):
    m = len(names)
    means = [sum(x[i] for x, _ in raw) / len(raw) for i in range(m)]
    stds = []
    for i in range(m):
        var = sum((x[i] - means[i]) ** 2 for x, _ in raw) / len(raw)
        stds.append(var ** 0.5 or 1.0)  # 0 분산은 1로(나눗셈 보호)
    samples = [({i: (x[i] - means[i]) / stds[i] for i in range(m)}, y) for x, y in raw]
    return samples, means, stds


def _split(rows, ratio=0.8):
    cut = int(len(rows) * ratio)
    return rows[:cut], rows[cut:]


def train(dataset: str, kind: str):
    """dataset=data/<dataset>.csv → models/<kind>.json. held-out 정확도 출력."""
    data_csv = os.path.join(HERE, "data", f"{dataset}.csv")
    out = os.path.join(OUT_DIR, f"{kind}.json")
    names, raw = _load(data_csv)
    samples, means, stds = _standardize(raw, names)
    train_s, test_s = _split(samples)
    print(f"[{kind}] samples={len(samples)} train={len(train_s)} test={len(test_s)} features={names}")
    w, b = train_logreg(train_s, len(names))

    tr = evaluate(train_s, w, b, THRESHOLD)
    te = evaluate(test_s, w, b, THRESHOLD)
    print(f"[{kind}] TRAIN acc={tr['accuracy']:.3f} f1={tr['f1']:.3f}")
    print(f"[{kind}] TEST  acc={te['accuracy']:.3f} prec={te['precision']:.3f} "
          f"rec={te['recall']:.3f} f1={te['f1']:.3f} (tp={te['tp']} fp={te['fp']} tn={te['tn']} fn={te['fn']})")

    os.makedirs(OUT_DIR, exist_ok=True)
    model = {
        "kind": kind,
        "featurizer": "tabular",
        "feature_names": names,
        "means": [round(v, 6) for v in means],
        "stds": [round(v, 6) for v in stds],
        "bias": b,
        "threshold": THRESHOLD,
        "weights": [round(x, 6) for x in w],
    }
    with open(out, "w", encoding="utf-8") as f:
        json.dump(model, f)
    print(f"[{kind}] wrote {out} ({os.path.getsize(out)} bytes)")
