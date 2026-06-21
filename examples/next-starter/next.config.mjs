/** @type {import('next').NextConfig} */
const nextConfig = {
  // 운영 시 리버스 프록시가 /api·/admin·/uploads는 rBoard로, 그 외는 이 앱으로 라우팅.
  // 개발 중 rBoard 이미지(/uploads)를 직접 쓰려면 RBOARD_API_URL 호스트를 허용하세요.
};
export default nextConfig;
