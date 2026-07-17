"use client";
// 매물 지도 (D-114) — Leaflet + OSM 타일, 직방식 가격 핀(divIcon). 클릭 시 매물 상세로.
// 서버 컴포넌트(page)가 /re/geo.json 을 fetch해 props로 넘긴다(브라우저 CORS 불필요).
import { useEffect, useRef } from "react";
import "leaflet/dist/leaflet.css";

export interface Pin {
  id: number;
  title: string;
  deal: string;
  price: string;
  lat: number;
  lng: number;
}

export default function ListingsMap({ pins }: { pins: Pin[] }) {
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!ref.current || pins.length === 0) return;
    let map: import("leaflet").Map | undefined;
    let cancelled = false;
    (async () => {
      const L = (await import("leaflet")).default;
      if (cancelled || !ref.current) return;
      map = L.map(ref.current, { scrollWheelZoom: false });
      const bounds = L.latLngBounds(pins.map((p) => [p.lat, p.lng] as [number, number]));
      map.fitBounds(bounds, { padding: [36, 36] });
      L.tileLayer("https://tile.openstreetmap.org/{z}/{x}/{y}.png", {
        attribution: '&copy; <a href="https://www.openstreetmap.org/copyright">OSM</a>',
        maxZoom: 18,
      }).addTo(map);
      for (const p of pins) {
        const icon = L.divIcon({
          className: "",
          html: `<div style="background:var(--c-primary-dark);color:#fff;font-weight:800;font-size:12px;
                   padding:3px 9px;border-radius:14px;white-space:nowrap;box-shadow:0 2px 6px rgba(0,0,0,.28);
                   transform:translate(-50%,-100%)">${p.price}</div>`,
          iconSize: [0, 0],
        });
        L.marker([p.lat, p.lng], { icon })
          .addTo(map)
          .bindTooltip(`${p.deal} · ${p.title}`, { direction: "top", offset: [0, -30] })
          .on("click", () => {
            window.location.href = `/listing/${p.id}`;
          });
      }
    })();
    return () => {
      cancelled = true;
      map?.remove();
    };
  }, [pins]);

  return (
    <div
      ref={ref}
      className="h-72 w-full overflow-hidden rounded-card border border-line shadow-card"
      aria-label="매물 지도"
    />
  );
}
