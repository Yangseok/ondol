"""이상 주문(사기 의심) 분류기 학습 (D-136 Phase 3, 표 계열). 공용 로직은 train_tabular.

data/order_dummy.csv → models/order_risk.json. 특징은 주문 시점 계산 가능한 신호
(주문금액·계정나이·품목수·이전주문수) — Rust order_features와 동일.
"""
from train_tabular import train

if __name__ == "__main__":
    train("order_dummy", "order_risk")
