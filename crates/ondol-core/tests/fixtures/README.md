# 테스트 전용 키 (§11-1 Apple 로그인)

Apple 자격증명 없이 **서명 검증기를 실제로 돌리기 위한** 키쌍이다.
`security::apple` 의 테스트가 이 키로 `id_token` 을 서명하고, 같은 키로 만든 JWKS 를
검증기에 넘긴다 — 그래야 "실 키가 생길 때까지 확인 불가"인 코드가 되지 않는다.

| 파일 | 무엇 |
|---|---|
| `test_rsa_private.pem` | id_token 서명용 (RS256). `test_rsa_n.txt` 가 이 키의 modulus |
| `test_rsa_private2.pem` | **다른 키로 서명한 토큰이 거부되는지** 확인용 |
| `test_rsa_n.txt` | 위 첫 키의 modulus (base64url) — JWKS 의 `n` |
| `test_ec_private.pem` | client_secret 서명용 (ES256, PKCS#8) — .p8 대역 |

**공개 저장소에 있으므로 어디에도 쓰이지 않는다.** 운영 키는 `.env`(D-026)로만 들어온다.
