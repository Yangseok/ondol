import { Badge } from "@ondol/front-ui";
import { getPost, getGeoPins } from "@/lib/api";
import ListingMiniMap from "../../ListingMiniMap";
import { cookies } from "next/headers";
import type { Metadata } from "next";
import { excerpt, jsonLd, listingJsonLd, pickLang } from "@ondol/front-lib";
import { t } from "@/lib/i18n";

export const revalidate = 60;

// 동적 SEO 메타 (D-125) — fetch는 ISR 캐시로 중복 제거된다.
export async function generateMetadata({ params }: { params: { id: string } }): Promise<Metadata> {
  try {
    const { data } = await getPost(params.id);
    const description = excerpt(data.content);
    return {
      title: data.title,
      description,
      openGraph: { title: data.title, description, type: "article" },
    };
  } catch {
    return {};
  }
}

export default async function ListingPage({ params }: { params: { id: string } }) {
  const lang = pickLang(cookies().get("lang")?.value);
  const tr = t(lang);
  let d;
  try {
    d = (await getPost(params.id)).data;
  } catch (e) {
    return (
      <div className="rounded-card border border-line bg-paper p-6 text-muted">
        {tr.err_item}
        <br />
        <small>{String(e)}</small>
      </div>
    );
  }
  const lines = d.content.split("\n");
  const dealPrice = lines[0] ?? "";
  const detail = lines[1] ?? "";
  const body = lines.slice(2).join("\n").trim();
  const sp = dealPrice.indexOf(" ");
  const deal = sp > 0 ? dealPrice.slice(0, sp) : dealPrice;
  const price = sp > 0 ? dealPrice.slice(sp + 1) : "";
  // 상세 미니맵 (D-129) — 지도 핀 소스(/re/geo.json)에서 이 매물 좌표를 찾는다(실패해도 본문은 렌더)
  let pin: { lat: number; lng: number } | undefined;
  try {
    pin = (await getGeoPins()).find((g) => String(g.id) === String(params.id));
  } catch {
    // 좌표 조회 실패 시 지도는 생략
  }
  return (
    <article className="mx-auto max-w-2xl">
      {/* 구조화 데이터 (D-166) — 매물도 검색엔진이 개체로 이해할 수 있는 유형이다. */}
      <script
        type="application/ld+json"
        dangerouslySetInnerHTML={{
          __html: jsonLd(
            listingJsonLd({
              name: d.title,
              description: excerpt(d.content),
            }),
          ),
        }}
      />
      <div className="relative aspect-video overflow-hidden rounded-2xl bg-gradient-to-br from-slate-300 to-slate-100">
        {deal && (
          <Badge variant="default" className="absolute left-3 top-3 rounded-md">
            {deal}
          </Badge>
        )}
        <span className="absolute bottom-4 right-5 text-5xl opacity-25">🏠</span>
      </div>
      <h1 className="mt-5 text-[24px] font-extrabold tracking-tight">{d.title}</h1>
      <div className="mt-1 text-[22px] font-extrabold text-primary-dark [font-variant-numeric:tabular-nums]">
        {price}
      </div>
      <div className="mt-1 text-sm text-muted">{detail}</div>
      <div className="mt-5 whitespace-pre-wrap border-t border-line pt-5 leading-7 text-ink/70">
        {body}
      </div>
      {/* 상세 미니맵 (D-129) — 이 매물 위치를 지도로 */}
      {pin && (
        <div className="mt-6">
          <h2 className="mb-2 text-sm font-extrabold text-ink">{tr.location}</h2>
          <ListingMiniMap lat={pin.lat} lng={pin.lng} label={price || d.title} />
        </div>
      )}
      <div className="mt-7 flex items-center gap-2.5">
        <span className="rounded-xl bg-primary px-7 py-3 text-[15px] font-bold text-white">
          {tr.visit}
        </span>
        <span className="rounded-xl border border-line px-5 py-3 text-[15px] text-muted">
          {tr.inquiry}
        </span>
      </div>
      <a href="/" className="mt-6 inline-block text-sm text-muted hover:text-primary">
        {tr.to_list}
      </a>
    </article>
  );
}
