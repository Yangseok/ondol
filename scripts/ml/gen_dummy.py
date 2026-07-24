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
# 가입 "시점에 실제로 계산 가능한" 신호만 쓴다(이메일·아이디 문자열). IP 재사용 등은 signup_ip
# 컬럼이 필요해 후속. 특징 계산은 Rust signup_features와 바이트 단위로 동일해야 한다(features.py 사양과 별개).
#   disposable_email      : 1=일회용 이메일 도메인
#   email_digit_ratio     : 이메일 로컬부의 숫자 비율(0~1)
#   email_local_len       : 이메일 로컬부 길이
#   username_digit_ratio  : 아이디의 숫자 비율(0~1)
#   username_len          : 아이디 길이
#   ip_reuse              : 같은 IP에서 가입한 다른 계정 수(D-136 B, 어뷰저 강한 신호)
SIGNUP_FEATURES = ["disposable_email", "email_digit_ratio", "email_local_len",
                   "username_digit_ratio", "username_len", "ip_reuse"]
DISPOSABLE = ["mailinator.com", "guerrillamail.com", "10minutemail.com",
              "tempmail.com", "throwaway.email", "yopmail.com"]
REAL_DOMAINS = ["gmail.com", "naver.com", "daum.net", "outlook.com", "kakao.com"]
WORDS = ["sunny", "river", "coding", "coffee", "maple", "quiet", "garden", "sky", "hello", "book"]


def digit_ratio(s: str) -> float:
    return sum(c.isdigit() for c in s) / max(1, len(s))


def make_abuser_identity():
    # 랜덤 문자열 + 많은 숫자 아이디, 일회용 도메인.
    local = "".join(rng.choice("abcdefghijklmnopqrstuvwxyz") for _ in range(rng.randint(2, 5))) \
        + "".join(rng.choice("0123456789") for _ in range(rng.randint(4, 8)))
    username = local
    domain = rng.choice(DISPOSABLE) if rng.random() < 0.8 else rng.choice(REAL_DOMAINS)
    return username, f"{local}@{domain}"


def make_normal_identity():
    # 단어 기반 아이디, 숫자 적음, 정상 도메인.
    local = rng.choice(WORDS) + (str(rng.randint(1, 99)) if rng.random() < 0.5 else "")
    username = local
    return username, f"{local}@{rng.choice(REAL_DOMAINS)}"


def identity_features(username: str, email: str) -> dict:
    local, _, domain = email.rpartition("@")
    if not local:  # '@' 없음
        local, domain = email, ""
    return {
        "disposable_email": 1.0 if domain.lower() in DISPOSABLE else 0.0,
        "email_digit_ratio": digit_ratio(local),
        "email_local_len": float(len(local)),
        "username_digit_ratio": digit_ratio(username),
        "username_len": float(len(username)),
    }


def gen_signup(n_each=300):
    rows = []
    for _ in range(n_each):
        u, e = make_abuser_identity()
        feat = identity_features(u, e)
        feat["ip_reuse"] = float(rng.randint(3, 15))   # 다계정
        rows.append((1, feat))
        u, e = make_normal_identity()
        feat = identity_features(u, e)
        feat["ip_reuse"] = float(rng.randint(1, 2))
        rows.append((0, feat))
    rng.shuffle(rows)
    path = os.path.join(DATA, "signup_dummy.csv")
    with open(path, "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["label"] + SIGNUP_FEATURES)
        for label, feat in rows:
            w.writerow([label] + [feat[k] for k in SIGNUP_FEATURES])
    print(f"[gen] {path}: {len(rows)} rows ({n_each} abuser / {n_each} normal)")


# ---- 표 형태: 이상 주문(사기 의심) ----
# 주문 "시점에 계산 가능한" 신호. 신규계정 고액 주문 + 이력 없음 = 전형적 사기 패턴.
#   order_total       : 주문 금액(원)
#   account_age_days  : 계정 나이(일)
#   item_count        : 품목 수
#   orders_prior      : 이전 주문 수
ORDER_FEATURES = ["order_total", "account_age_days", "item_count", "orders_prior"]


def make_anomaly_order():
    return {
        "order_total": rng.randint(100_000, 2_000_000),  # 고액
        "account_age_days": rng.randint(0, 2),            # 갓 만든 계정
        "item_count": rng.randint(3, 10),
        "orders_prior": 0,                                # 이력 없음
    }


def make_normal_order():
    return {
        "order_total": rng.randint(5_000, 150_000),
        "account_age_days": rng.randint(20, 1000),
        "item_count": rng.randint(1, 5),
        "orders_prior": rng.randint(0, 30),
    }


def gen_order(n_each=300):
    rows = []
    for _ in range(n_each):
        rows.append((1, make_anomaly_order()))
        rows.append((0, make_normal_order()))
    rng.shuffle(rows)
    path = os.path.join(DATA, "order_dummy.csv")
    with open(path, "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["label"] + ORDER_FEATURES)
        for label, feat in rows:
            w.writerow([label] + [feat[k] for k in ORDER_FEATURES])
    print(f"[gen] {path}: {len(rows)} rows ({n_each} anomaly / {n_each} normal)")


# ---- 텍스트 다중 클래스: 자동 태깅(카테고리 분류) ----
# 데모용 카테고리. 실제 사용 시엔 사이트 게시판의 실제 카테고리로 라벨링해 재학습해야 한다(README).
TAG_TEMPLATES = {
    "질문": [
        "이거 어떻게 하나요? 방법 아시는 분 계신가요?",
        "설정하다 막혔는데 도와주세요. 왜 안 되는지 궁금합니다.",
        "혹시 이 오류 해결 방법 아시는 분? 질문드려요.",
        "How do I configure this? Any help appreciated.",
        "궁금한 게 있어서 질문 남깁니다. 답변 부탁드려요.",
    ],
    "후기": [
        "써보니 배터리 오래가고 좋네요. 추천합니다.",
        "한 달 사용 후기입니다. 장단점 정리해봤어요.",
        "생각보다 별로였어요. 솔직 리뷰 남깁니다.",
        "Tried it for a week, here is my honest review.",
        "구매 후기 공유해요. 가성비 괜찮습니다.",
    ],
    "공지": [
        "서버 점검 안내드립니다. 오늘 밤 접속이 제한됩니다.",
        "업데이트 공지입니다. 새 기능이 추가되었습니다.",
        "이용 규칙 안내입니다. 반드시 확인 부탁드립니다.",
        "Scheduled maintenance notice for this weekend.",
        "중요 공지: 정책이 변경되었으니 참고 바랍니다.",
    ],
    "잡담": [
        "오늘 날씨 좋네요. 다들 점심 뭐 드셨어요?",
        "그냥 심심해서 글 남겨봅니다 ㅋㅋ",
        "주말 잘 보내세요~ 오늘도 화이팅!",
        "Just saying hi, hope everyone is doing well.",
        "요즘 뭐하고 지내시나요? 소소한 잡담 환영.",
    ],
}


def gen_autotag(n_each=150):
    rows = []
    for cat, templates in TAG_TEMPLATES.items():
        for _ in range(n_each):
            base = rng.choice(templates)
            if rng.random() < 0.4:
                base += " " + rng.choice(templates)
            rows.append((cat, base))
    rng.shuffle(rows)
    path = os.path.join(DATA, "autotag_dummy.csv")
    with open(path, "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["label", "text"])
        w.writerows(rows)
    print(f"[gen] {path}: {len(rows)} rows ({len(TAG_TEMPLATES)} categories x {n_each})")


if __name__ == "__main__":
    gen_text()
    gen_signup()
    gen_order()
    gen_autotag()
