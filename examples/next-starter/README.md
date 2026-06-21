# rBoard 헤드리스 Next 스타터 (D-066 P3)

rBoard를 **헤드리스 CMS**로 쓰는 레퍼런스 Next.js(App Router) 프론트엔드.
`GET /api/site`(공개·CORS)에서 사이트 메타·네비게이션·**디자인 토큰**·렌더 모드를 받아
크롬을 그리고, `/api/v1/*`로 콘텐츠를 읽는다.

## 빠른 시작
```bash
cp .env.example .env.local      # RBOARD_API_URL 지정 (예: http://127.0.0.1:3000)
npm install
npm run dev                     # http://localhost:3001
```

rBoard 관리자 → 설정에서 **렌더 모드 = headless** 로 두면, 운영 시 리버스 프록시가
`/`는 이 Next 앱으로, `/api`·`/admin`·`/uploads`는 rBoard로 라우팅하도록 구성한다.

## 구성
- `lib/rboard.ts` — API 클라이언트(`getSite`, `getBoards`, `getPosts` …). ISR(`revalidate`) 사용.
- `app/layout.tsx` — `/api/site`의 디자인 토큰을 CSS 변수로 주입 + 메뉴 렌더.
- `app/page.tsx` — 홈(게시판/최근 글).
- `app/api/revalidate/route.ts` — rBoard 웹훅(D-057)이 발행 시 호출 → 온디맨드 재검증.

## 재검증(ISR) 연동
rBoard 관리자 → API 연동(웹훅)에서 글 발행 이벤트를 이 앱의
`POST /api/revalidate?secret=...&tag=posts` 로 보내도록 등록하면, 글이 발행될 때마다
정적 페이지가 자동 갱신된다(Next on-demand revalidation).
