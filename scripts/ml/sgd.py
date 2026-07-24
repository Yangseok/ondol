"""순수 파이썬 로지스틱 회귀(SGD) — numpy/sklearn 없이. 더미 규모(수백~수천 표본)에 충분.

특징은 희소 dict({index: value})로 받는다(텍스트 해싱·표 형태 모두 호환).
학습 결과는 dense weights[dim] + bias. Rust는 sigmoid(bias + Σ w[i]*x[i])로 추론한다.
"""
import math
import random


def sigmoid(z: float) -> float:
    if z >= 0:
        return 1.0 / (1.0 + math.exp(-z))
    ez = math.exp(z)
    return ez / (1.0 + ez)


def train_logreg(samples, dim, epochs=40, lr=0.2, l2=1e-4, seed=42):
    """samples: [(feats_dict, label 0|1), ...] → (weights[dim], bias).

    L2 정규화 + 셔플 SGD. 결정적(seed 고정)이라 학습 테스트가 재현된다.
    """
    rng = random.Random(seed)
    w = [0.0] * dim
    b = 0.0
    idx = list(range(len(samples)))
    for _ in range(epochs):
        rng.shuffle(idx)
        for j in idx:
            feats, y = samples[j]
            z = b + sum(w[i] * v for i, v in feats.items())
            p = sigmoid(z)
            g = p - y  # dL/dz (로지스틱 손실)
            b -= lr * g
            for i, v in feats.items():
                w[i] -= lr * (g * v + l2 * w[i])
    return w, b


def predict_proba(feats, w, b):
    return sigmoid(b + sum(w[i] * v for i, v in feats.items() if i < len(w)))


def evaluate(samples, w, b, threshold=0.5):
    """정확도·정밀도·재현율 계산 — 학습 테스트 리포트용."""
    tp = fp = tn = fn = 0
    for feats, y in samples:
        pred = 1 if predict_proba(feats, w, b) >= threshold else 0
        if pred == 1 and y == 1:
            tp += 1
        elif pred == 1 and y == 0:
            fp += 1
        elif pred == 0 and y == 0:
            tn += 1
        else:
            fn += 1
    n = max(1, tp + fp + tn + fn)
    acc = (tp + tn) / n
    prec = tp / (tp + fp) if (tp + fp) else 0.0
    rec = tp / (tp + fn) if (tp + fn) else 0.0
    f1 = 2 * prec * rec / (prec + rec) if (prec + rec) else 0.0
    return {"n": n, "accuracy": acc, "precision": prec, "recall": rec, "f1": f1,
            "tp": tp, "fp": fp, "tn": tn, "fn": fn}
