<div align="center">

# 🔥 Ondol

**Rust製のあたたかいオールインワンCMS** — 掲示板・ショップ・Wiki・ブログ、そしてAI執筆スタジオまで一つ屋根の下に。

[English](README.md) · [日本語](README.ja.md) · [한국어](README.ko.md)

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust)
![PostgreSQL](https://img.shields.io/badge/PostgreSQL-16-336791?logo=postgresql&logoColor=white)

</div>

> **オンドル（Ondol・온돌）** は家を暖める韓国伝統の床暖房。その名の通り、
> *コミュニティが集う、居心地のよい一つの場所* を目指しています。韓国の *Gnuboard* に着想を得て Rust で作り直しました。

Rust の「CMS」は多くが単一用途（静的サイトジェネレータ・フォーラム・ブログ）です。
**Ondol は空白のニッチを埋めます — 単一バイナリで動く、WordPress／Gnuboard 級の動的CMS。**
メモリ安全・高速・セルフホスト容易。

---

## スクリーンショット

> _スクリーンショットは準備中です。_ `docs/screenshots/` に画像を置くと下のリンクが表示されます。

| 掲示板 | 管理ダッシュボード | AI執筆スタジオ |
|:---:|:---:|:---:|
| ![Board](docs/screenshots/board.png) | ![Admin](docs/screenshots/admin.png) | ![AI Studio](docs/screenshots/ai-studio.png) |

---

## 主な機能

- 📋 **掲示板** — カテゴリ、ネスト返信、板ごとの権限レベル、ポイント、秘密投稿、お知らせ、タグ、添付、全文検索
- 👥 **会員 & RBAC** — レベル制、ロールグループ、自動昇格、休眠／退会フロー、板ごとの複数管理者
- 🛒 **ショップ** — 商品・オプション、カート、注文、在庫、送料、追跡番号、レビュー、ポイント（Gnuboard *Youngcart* 相当）
- 📚 **Wiki & ブログ** — バージョン管理・アクセス制御付きWiki、掲示板エンジンを再利用したブログスキン
- 🤖 **AI執筆スタジオ** — 長編の自動執筆（目次→執筆→レビュー→公開）＋管理者向け執筆補助。**ローカル Ollama／クラウド** を抽象化し、**APIキーを暗号化保存**
- 🛡️ **セキュリティ** — CSRF、インプロセスWAF（ボット・スキャナ遮断）、RBAC、OAuth2（PKCE・リフレッシュ・Webhook・OpenAPI）、SSRF対策、AES-256-GCM 秘密情報暗号化、bcrypt をブロッキングプールに隔離
- 🔎 **SEO** — OpenGraph/Twitter、JSON-LD（Article/Product/Breadcrumb）、sitemap・robots、非公開ページ noindex
- ⚡ **モダンな SSR** — Tera サーバーレンダリング ＋ **htmx アイランド**（一覧検索／ページ送り・コメントを全画面リロードなしで更新）
- 🧩 **派生サイトのための骨格** — `SiteHooks` ＋ テンプレートオーバーレイでコアを触らず新サービスを拡張
- 🧰 **運用対応** — バージョン管理されたスキーママイグレーション（起動時に自動適用）、構造化ログ（`tracing`）、i18n 基盤、アンケート・FAQ・問い合わせ・メッセージ・通知・メールテンプレート・アクセス統計

## 技術スタック

| 領域 | 選択 |
|------|------|
| 言語 / ランタイム | Rust + Tokio |
| Web フレームワーク | Axum 0.8 |
| データアクセス | SeaORM（単純）+ sqlx（結合・集計） |
| データベース | PostgreSQL 16（+ pgvector、任意） |
| テンプレート | Tera (SSR) + htmx |
| セッション | tower-sessions（PostgreSQL ストア） |

## クイックスタート

```bash
# 1. 設定
cp .env.example .env          # DB・ポート・アップロード上限・SMTP・APP_SECRET など

# 2. 開発用 DB（PostgreSQL 16）
docker compose up -d

# 3. 実行
cargo run                     # http://127.0.0.1:3000
```

管理者アカウントは `admin`。初回起動時に初期パスワードがコンソールへ **1回だけ** 出力されます
（`.env` の `ADMIN_INITIAL_PASSWORD` で指定可）。スキーマは起動時に自動作成・マイグレーションされます。

## ドキュメント

- [アーキテクチャ](docs/ARCHITECTURE.md) · [意思決定 (ADR)](docs/DECISIONS.md) · [ロードマップ](docs/ROADMAP.md)
- デプロイ: [CI/CD (Docker + GHCR)](docs/DEPLOY-CICD.md) · [ネイティブ (systemd)](docs/DEPLOY.md)
- [派生サイト](docs/DERIVED-SITES.md) · [テーマシステム](docs/THEME-SYSTEM.md)

## コントリビュート

Issue・PR 歓迎します。提出前にテストを実行してください:

```bash
docker compose up -d
cargo test --workspace
```

## ライセンス

[MIT](LICENSE) © tenbilsoft

**同梱サードパーティ:** [htmx](https://htmx.org/) (0BSD) · [TOAST UI Editor](https://ui.toast.com/tui-editor) (MIT)
