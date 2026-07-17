<div align="center">

# 🔥 Ondol

**A warm, batteries-included CMS in Rust** — boards, shop, wiki, blog & an AI authoring studio, all under one roof.

[English](README.md) · [日本語](README.ja.md) · [한국어](README.ko.md)

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust)
![PostgreSQL](https://img.shields.io/badge/PostgreSQL-16-336791?logo=postgresql&logoColor=white)
After pushing to GitHub, enable the CI badge:
![CI](https://github.com/Yangseok/ondol/actions/workflows/ci.yml/badge.svg)

</div>

> **Ondol** (온돌) is the traditional Korean underfloor heating that keeps a home warm — the idea behind this
> project: a single, cozy place where your whole community lives. Inspired by Korea's *Gnuboard*, rebuilt in Rust.

Most Rust "CMS" projects are single-purpose (a static-site generator, a forum, a blog). **Ondol fills the empty
niche: a full, dynamic, WordPress/Gnuboard-class CMS in a single binary** — memory-safe, fast, and self-hostable.

---

## Screenshots


| Board | Admin dashboard | AI authoring studio |
|:---:|:---:|:---:|
| ![Board](docs/screenshots/board.png) | ![Admin](docs/screenshots/admin.png) | ![AI Studio](docs/screenshots/ai-studio.png) |

---

## Features

- 📋 **Boards** — categories, nested comments, per-board permission levels, points, secret posts, notices, tags, attachments, full-text search
- 👥 **Members & RBAC** — level system, role groups, auto-promotion, dormant/withdrawal flows, multi-admin per board
- 🛒 **Shop** — products & options, cart, orders, inventory, shipping fees, tracking, reviews, points (Gnuboard *Youngcart*-class)
- 📚 **Wiki & Blog** — versioned wiki with access control; blog skin reusing the board engine
- 🤖 **AI authoring studio** — long-form book generation (outline → draft → review → publish) + admin writing assist, with a provider abstraction (**local Ollama or cloud**) and **encrypted API keys**
- 🛡️ **Security** — CSRF, in-process WAF (bot/scanner blocking), RBAC, OAuth2 (PKCE, refresh, webhooks, OpenAPI), SSRF guards, AES-256-GCM secret encryption, bcrypt isolated on a blocking pool
- 🔎 **SEO** — OpenGraph/Twitter, JSON-LD (Article/Product/Breadcrumb), sitemap & robots, per-page noindex
- ⚡ **Modern SSR** — Tera server-rendering + **htmx islands** (list search / pagination / comments update without full reloads)
- 🧩 **Skeleton for derived sites** — build new services on top via `SiteHooks` + template overlay, keeping the core untouched
- 🧰 **Ops-ready** — versioned schema migrations (auto-applied on boot), structured logging (`tracing`), i18n scaffold, polls · FAQ · 1:1 inquiry · messages · notifications · mail templates · visitor stats

## Tech stack

| Area | Choice |
|------|--------|
| Language / runtime | Rust + Tokio |
| Web framework | Axum 0.8 |
| Data access | SeaORM (simple) + sqlx (joins/aggregates) |
| Database | PostgreSQL 16 (+ pgvector, optional) |
| Templates | Tera (SSR) + htmx |
| Sessions | tower-sessions (PostgreSQL store) |

## Quick start

```bash
# 1. Config
cp .env.example .env          # edit DB, port, upload size, SMTP, APP_SECRET …

# 2. Dev database (PostgreSQL 16)
docker compose up -d

# 3. Run
cargo run                     # http://127.0.0.1:3000
```

The admin account is `admin`; the initial password is printed **once** to the console on first boot
(or set `ADMIN_INITIAL_PASSWORD` in `.env`). The schema is created/migrated automatically on startup.

## Documentation

- [Architecture](docs/ARCHITECTURE.md) · [Decisions (ADR)](docs/DECISIONS.md) · [Roadmap](docs/ROADMAP.md)
- Deploy: [CI/CD (Docker + GHCR)](docs/DEPLOY-CICD.md) · [Native (systemd)](docs/DEPLOY.md) · [Operations & updates](docs/OPERATIONS.md)
- [Derived sites](docs/DERIVED-SITES.md) · [Theme system](docs/THEME-SYSTEM.md)

## Derived sites (portfolio starters, D-111)

In-repo starters, each shipped as **server-rendered (Tera theme) + headless (Next.js)** on one backend.
Run with `scripts/catalog.sh <id>` (track A) and `pnpm --filter <id>-front dev` in `fronts/` (track B).
Details: [docs/DERIVED-CATALOG.md](docs/DERIVED-CATALOG.md) · per-site notes in `sites/<id>/docs/SITE.md`.

| id | Type | Base | id | Type | Base |
|---|---|---|---|---|---|
| `community` | Gallery community | v0.1.1 | `shop` | Minimal commerce | v0.1.1 |
| `forum` | Threaded Q&A forum | v0.1.1 | `jobs` | Job board | v0.1.1 |
| `blog` | Editorial blog | v0.1.1 | `realestate` | Listings board | v0.1.1 |
| `magazine` | Multi-author magazine | v0.1.1 | `reserve` | Seat booking | v0.1.1 |
| `wiki` | Docs / knowledge base | v0.1.1 | `studio` | Book reader / studio | v0.1.1 |

## Contributing

Issues and PRs welcome. Run the test suite before submitting:

```bash
docker compose up -d
cargo test --workspace
```

## License

[MIT](LICENSE) © Yangseok

**Bundled third-party:** [htmx](https://htmx.org/) (0BSD) · [TOAST UI Editor](https://ui.toast.com/tui-editor) (MIT)
