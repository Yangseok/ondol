// Ondol 트랙 B 공유 디자인 시스템 (D-111 §4) — shadcn 방식(cva + cn)의 공용 컴포넌트.
// 유형별 프런트는 여기의 프리미티브를 조합하고, 유형 고유 레이아웃만 자체 구현한다.
export { cn } from "./lib/cn";
export { Badge, badgeVariants } from "./components/badge";
export { Button, buttonVariants } from "./components/button";
export { Card, CardBody } from "./components/card";
export { SiteHeader, LangBadges } from "./components/site-header";
export { ErrorNote } from "./components/error-note";
export { Pager } from "./components/pager";
export { NotFoundState, ErrorState, LoadingState } from "./components/boundary";
export { SearchForm, SearchResults, searchLabel } from "./components/search-box";
