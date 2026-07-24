"""학습용 더미 데이터 생성 (D-136 Phase 3).

실데이터(moderation_events)가 쌓이기 전에 파이프라인을 검증하려는 용도.
- data/spam_dummy.csv   : label(spam|ham), text  — 텍스트 분류(A)
- data/signup_dummy.csv : label(1|0) + 표 형태 특징 — 가입 위험(D)

스팸은 글자 비틀기(비.아.그.라)까지 섞어 문자 n-gram이 잡는지 본다.
결정적(seed 고정)이라 재현된다.
"""
import csv
import os
import random

HERE = os.path.dirname(os.path.abspath(__file__))
DATA = os.path.join(HERE, "data")
os.makedirs(DATA, exist_ok=True)

rng = random.Random(1234)

# ---- 텍스트: 스팸/정상 구성 요소 ----
SPAM_HOOKS = [
    "비아그라 최저가", "카지노 첫충 보너스", "무담보 대출 당일", "성인 애인대행",
    "코인 리딩방 수익인증", "명품 레플리카 도매", "네임드 사다리 총판", "먹튀검증 보증업체",
    "viagra cheap pills", "casino free spins", "hot singles near you", "crypto pump signal",
    "instant payday loan", "replica watches sale", "SEO backlinks cheap", "work from home $5000",
]
SPAM_TAILS = [
    "지금 클릭 → http://spam.example/{n}", "카톡 ID: promo{n}", "텔레 @deal{n}",
    "010-{n}-{n} 문의", "click here http://bit.ly/{n}", "DM me now", "24시간 상담 가능",
]
HAM_POSTS = [
    "오늘 회의 내용 정리해서 공유드립니다. 확인 부탁해요.",
    "주말에 등산 다녀왔는데 날씨가 정말 좋았어요.",
    "이 라이브러리 설정하다가 막혔는데 혹시 아시는 분?",
    "신제품 리뷰 잘 봤습니다. 배터리 지속시간이 궁금하네요.",
    "점심 메뉴 추천 받아요. 회사 근처 맛집 없나요?",
    "질문 있습니다. 마이그레이션 순서가 어떻게 되나요?",
    "감사합니다 덕분에 문제 해결했어요!",
    "Thanks for the detailed write-up, this really helped.",
    "Has anyone tried the new API? Curious about rate limits.",
    "Great meetup yesterday, looking forward to the next one.",
    "번역 오류 하나 발견해서 제보합니다. 3번 문단이요.",
    "환불 절차가 궁금해서 문의드려요. 영업일 기준 며칠 걸리나요?",
]


def obfuscate(s: str) -> str:
    """스팸 회피용 글자 비틀기(무작위)."""
    if rng.random() < 0.5:
        sep = rng.choice([".", " ", "*", "_"])
        s = sep.join(s)
    return s


def make_spam() -> str:
    hook = rng.choice(SPAM_HOOKS)
    if rng.random() < 0.4:
        hook = obfuscate(hook)
    tail = rng.choice(SPAM_TAILS).replace("{n}", str(rng.randint(100, 9999)))
    parts = [hook, tail]
    rng.shuffle(parts)
    return " ".join(parts)


def make_ham() -> str:
    post = rng.choice(HAM_POSTS)
    if rng.random() < 0.3:
        post += " " + rng.choice(HAM_POSTS)
    return post


def gen_text(n_each=300):
    rows = [("spam", make_spam()) for _ in range(n_each)]
    rows += [("ham", make_ham()) for _ in range(n_each)]
    rng.shuffle(rows)
    path = os.path.join(DATA, "spam_dummy.csv")
    with open(path, "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["label", "text"])
        w.writerows(rows)
    print(f"[gen] {path}: {len(rows)} rows ({n_each} spam / {n_each} ham)")


# ---- 표 형태: 가입 위험(어뷰저) ----
# 특징: account_age_sec(가입 후 첫 글까지, 낮을수록 위험), ip_reuse(같은 IP 가입 수),
#       disposable_email(1=일회용 도메인), has_profile(1=프로필 작성), posts_first_hour(가입 첫 시간 글수)
SIGNUP_FEATURES = ["account_age_sec", "ip_reuse", "disposable_email", "has_profile", "posts_first_hour"]


def make_abuser():
    return {
        "account_age_sec": rng.randint(5, 120),       # 가입 직후 바로 활동
        "ip_reuse": rng.randint(3, 15),               # 한 IP에서 다계정
        "disposable_email": 1 if rng.random() < 0.7 else 0,
        "has_profile": 0 if rng.random() < 0.8 else 1,
        "posts_first_hour": rng.randint(5, 30),       # 첫 시간에 도배
    }


def make_normal():
    return {
        "account_age_sec": rng.randint(300, 86400),
        "ip_reuse": rng.randint(1, 2),
        "disposable_email": 1 if rng.random() < 0.05 else 0,
        "has_profile": 1 if rng.random() < 0.7 else 0,
        "posts_first_hour": rng.randint(0, 3),
    }


def gen_signup(n_each=300):
    rows = []
    for _ in range(n_each):
        rows.append((1, make_abuser()))
        rows.append((0, make_normal()))
    rng.shuffle(rows)
    path = os.path.join(DATA, "signup_dummy.csv")
    with open(path, "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["label"] + SIGNUP_FEATURES)
        for label, feat in rows:
            w.writerow([label] + [feat[k] for k in SIGNUP_FEATURES])
    print(f"[gen] {path}: {len(rows)} rows ({n_each} abuser / {n_each} normal)")


if __name__ == "__main__":
    gen_text()
    gen_signup()
