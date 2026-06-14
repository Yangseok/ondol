-- 전용 테스트 DB 생성 (D-044). docker volume 최초 초기화 시 1회 실행된다.
-- 기존 볼륨(이미 기동했던 개발 환경)에는 적용되지 않지만, 테스트 하네스가
-- 없으면 자동 생성하므로(common/mod.rs::ensure_test_db) 무방하다.
CREATE DATABASE rboard_test;
