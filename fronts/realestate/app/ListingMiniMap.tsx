"use client";
// 매물 상세 미니맵 (D-129) — 단일 매물 위치를 Leaflet+OSM으로. ListingsMap과 같은 스택 재사용.
// 서버 컴포넌트(상세 page)가 /re/geo.json에서 해당 매물 좌표를 찾아 props로 넘긴다.
import { useEffect, useRef } from "react";
import "leaflet/dist/leaflet.css";

export default function ListingMiniMap({
  lat,
  lng,
  label,
}: {
  lat: number;
  lng: number;
  label: string;
}) {
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!ref.current) return;
    let map: import("leaflet").Map | undefined;
    let cancelled = false;
    (async () => {
      const L = (await import("leaflet")).default;
      if (cancelled || !ref.current) return;
      map = L.map(ref.current, { scrollWheelZoom: false, zoomControl: true }).setView([lat, lng], 15);
      L.tileLayer("https://tile.openstreetmap.org/{z}/{x}/{y}.png", {
        attribution: '&copy; <a href="https://www.openstreetmap.org/copyright">OSM</a>',
        maxZoom: 18,
      }).addTo(map);
      const icon = L.divIcon({
        className: "",
        html: `<div style="background:var(--c-primary-dark);color:#fff;font-weight:800;font-size:12px;
                 padding:3px 9px;border-radius:14px;white-space:nowrap;box-shadow:0 2px 6px rgba(0,0,0,.28);
                 transform:translate(-50%,-100%)">${label}</div>`,
        iconSize: [0, 0],
      });
      L.marker([lat, lng], { icon }).addTo(map);
    })();
    return () => {
      cancelled = true;
      map?.remove();
    };
  }, [lat, lng, label]);

  return (
    <div
      ref={ref}
      className="h-56 w-full overflow-hidden rounded-card border border-line shadow-card"
      aria-label="매물 위치 지도"
    />
  );
}
