"""가입 위험(어뷰저) 분류기 학습 (D-136 Phase 3, 표 계열). 공용 로직은 train_tabular.

data/signup_dummy.csv → models/signup_risk.json. 특징은 가입 시점 계산 가능한 신원 신호
(이메일 일회용도메인·숫자비율·길이, 아이디 숫자비율·길이) — Rust signup_features와 동일.
"""
from train_tabular import train

if __name__ == "__main__":
    train("signup_dummy", "signup_risk")
