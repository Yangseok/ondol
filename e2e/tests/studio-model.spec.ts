import { test, expect, type Page } from '@playwright/test';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

// 한 화면 집필의 저장(D-322)을 무작위 순서로 시험한다(모델 기반).
//
// 진짜 화면(node.html)과 진짜 스크립트(studio-frame.js·studio-write.js)를 틀(iframe)에 넣고, 시계와 서버만 가짜로 바꾼다. 서버 모형의 판정은
// application/studio_draft.rs·studio_section.rs 와 같다. 씨앗이 같으면 행동도 같다. 매 걸음 보는 것:
//   (가) 사용자가 쓴 글은 화면에서 바뀌거나, 초안에서 덮이거나, 화면을 떠날 때 서버 어딘가에 남아 있다.
//        이어 고친 글이 자기 앞 초안을 덮는 것과, 다른 탭이 그 초안을 보고 고쳐 덮는 것만 예외다.
//   (나) "저장됨"·"임시 저장됨"이면 화면의 글이 서버에 있다.
//   (다) 연결과 로그인이 정상이고 충돌·빈 글이 아니면, 저장 안 된 글은 20초 안에 보낸다.
//   (라) 혼자 쓰면 충돌이 없다. 30초 넘게 늦은 저장이 화면을 떠나거나 글을 바꾼 뒤에 닿은 때만 예외다.
//   (마) "글 되살리기"는 비우기 직전에 화면에 있던 글을 돌려준다. 1초 안에 잇따라 지운 것은 한 번에 지운 것으로 본다.
//        빈 화면을 채우는 다른 글은 서버에 있는 것뿐이다.
//   (바) "글 되살리기"를 누를 때 서버에 있던 초안은, 누른 뒤에 보낸 어떤 저장이 덮거나 버려도 본문·초안·버전에 남는다.
//        그 화면이 떠 있는 동안이다. 누르기 전에 떠난 요청이 늦게 덮는 것은 예외다.
//
// 재현: STUDIO_SEED=123 npx playwright test studio-model   많이: STUDIO_SEEDS=20000 …   다른 코드로: STUDIO_JS=/path.js …

const STATIC = path.join(path.dirname(fileURLToPath(import.meta.url)), '../../static');
const FILE = process.env.STUDIO_JS ?? path.join(STATIC, 'studio-write.js');
const ONE = Number(process.env.STUDIO_SEED ?? 0);
const SEEDS = ONE ? 1 : Number(process.env.STUDIO_SEEDS ?? 800);
const FIRST = ONE || Number(process.env.STUDIO_FIRST ?? 1);
const STEPS = 60;

type Failure = { seed: number; why: string; log: string[] };
type Result = { failures: Failure[]; count: Record<string, number> };

/** 브라우저 안에서 돈다 — 바깥 변수를 쓰지 않는다. */
async function explore({ html, js, first, seeds, steps }: { html: string; js: string; first: number; seeds: number; steps: number }): Promise<Result> {
  const count: Record<string, number> = {};
  const failures: Failure[] = [];
  const tally = (k: string) => { count[k] = (count[k] ?? 0) + 1; };
  const norm = (s: string) => s.replace(/\r\n?/g, '\n').trim();
  const template = new DOMParser().parseFromString(html, 'text/html');
  const nativeValue = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!;
  // 밀린 마이크로태스크(응답을 읽는 약속 사슬)를 모두 끝낸다.
  const pipe = new MessageChannel();
  let wake: (() => void) | null = null;
  pipe.port1.onmessage = () => wake?.();
  const settle = () => new Promise<void>((r) => { wake = r; pipe.port2.postMessage(0); });

  async function run(seed: number) {
    let a = seed * 2654435761 >>> 0;
    const rnd = () => { a = (a + 0x6d2b79f5) | 0; let t = Math.imul(a ^ (a >>> 15), 1 | a); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
    const chance = (p: number) => rnd() < p;
    const pick = <T,>(xs: T[]) => xs[Math.floor(rnd() * xs.length)];
    const between = (lo: number, hi: number) => lo + Math.floor(rnd() * (hi - lo));
    const log: string[] = [];
    const bad = (why: string): never => { throw Object.assign(new Error(why), { found: true }); };
    let broken: Error | null = null; // 콜백 안에서 찾은 것 — 다음 걸음에서 던진다
    const flaky = pick([0, 0.1, 0.35]), slow = pick([50, 400, 3000]), solo = seed % 3 === 0;

    // ── 시계 ──
    let now = 0, tick = 0;
    const events = new Map<number, { at: number; fn: () => void; page?: object }>();
    const later = (ms: number, fn: () => void, page?: object) => { events.set(++tick, { at: now + Math.max(0, ms || 0), fn, page }); return tick; };

    // ── 서버 ──
    type Rev = { id: number; content: string; reason: string };
    type Screen = { before: string; restores: number; guard: Map<string, number>; chain: Set<string>; win: Window & typeof globalThis; ta: HTMLTextAreaElement; frame: HTMLIFrameElement; left: { id: number; gone: boolean } | null; busy: number; idle: number };
    let word = 0, seq = 0, revs = 0, since = 0; // since: 지금 처리하는 요청을 보낼 때까지 되살린 횟수
    const fresh = (tag = 'w') => `${tag}${++word}`;
    const srv = { version: 0, body: '', draft: null as { v: number; base: number; content: string } | null, revs: [] as Rev[], token: 'k0', session: true, online: true };
    const others = new Set<string>(); // 다른 탭이 보고 덮은 글
    const archived = (s: string) => srv.revs.some((r) => norm(r.content) === norm(s));
    const held = (s: string) => !s.trim() || norm(srv.body) === norm(s) || (!!srv.draft && norm(srv.draft.content) === norm(s)) || archived(s) || others.has(norm(s));
    const conflict = (s: string) => { if (!srv.revs.some((r) => r.content === s)) srv.revs.push({ id: ++revs, content: s, reason: 'conflict' }); };
    /** 충돌 버전은 오래되면 지워지므로 이미 있는 글로 치지 않는다. */
    function keepDraft(s: string) {
      const kept = srv.revs.filter((r) => r.reason !== 'conflict' && norm(r.content) === norm(s)).at(-1)?.id;
      if (!kept) srv.revs.push({ id: ++revs, content: s, reason: 'draft' });
      return kept ?? revs;
    }
    function dropDraft(by: Screen | null, next = '') {
      const old = srv.draft!.content;
      srv.draft = null;
      const nth = by?.guard.get(norm(old)) ?? Infinity;
      if (norm(old) !== norm(next)) by?.guard.delete(norm(old));
      if (norm(old) === norm(next) || held(old)) return;
      if (nth <= since) bad(`(바) 되살릴 때 서버에 있던 초안을 남기지 않고 덮었다: "${old}" → "${next}"`);
      if (!by) others.add(norm(old));
      else if (!by.chain.has(norm(old))) bad(`(가) 서버의 초안을 남기지 않고 덮었다: "${old}"`);
    }
    function setBody(content: string, reason: string, keep = content) {
      if (content !== srv.body) srv.version++;
      srv.body = content;
      srv.revs.push({ id: ++revs, content: keep, reason });
    }
    const facts = () => ({ current_version: srv.version, current_draft_version: srv.draft?.v ?? 0 });
    const api: Record<string, (f: Record<string, string>, by: Screen | null) => [number, object]> = {
      draft(f, by) {
        const content = norm(f.content) ? f.content.replace(/\r\n?/g, '\n') : '', base = +f.base_version, dv = +f.draft_version;
        if (!content) return [422, { error: 'empty' }];
        if (base === srv.version && dv === (srv.draft?.v ?? 0)) {
          if (f.keep_replaced === '1' && srv.draft) conflict(srv.draft.content);
          if (f.keep_replaced === 'draft' && srv.draft) keepDraft(srv.draft.content);
          if (srv.draft) dropDraft(by, content);
          srv.draft = { v: ++seq, base, content };
          return [200, { ok: true, draft_version: seq }];
        }
        if (srv.draft ? srv.version === base && srv.draft.content === content : norm(srv.body) === norm(content)) return [200, { ok: true, draft_version: srv.draft?.v ?? 0 }];
        conflict(content);
        return [409, { error: 'conflict', ...facts() }];
      },
      'draft/discard'(f, by) {
        if (srv.draft && srv.draft.v !== +f.draft_version) return [409, { error: 'conflict', ...facts() }];
        if (srv.draft) dropDraft(by);
        return [200, { ok: true, draft_version: 0 }];
      },
      edit(f, by) {
        const content = norm(f.content);
        if (!content && norm(srv.body)) return [422, { error: 'empty' }];
        const unchanged = content === norm(srv.body);
        if (!unchanged && +f.base_version !== srv.version) { conflict(content); return [409, { error: 'conflict', ...facts() }]; }
        if (!unchanged) setBody(content, 'edited');
        if (srv.draft && (srv.draft.v === +f.draft_version || (!unchanged && norm(srv.draft.content) === content))) dropDraft(by, content);
        return [200, { ok: true, unchanged, content_version: srv.version }];
      },
      revert(f) {
        if (+f.base_version !== srv.version) return [409, { error: 'conflict', ...facts() }];
        const rev = srv.revs.find((r) => r.id === +f.rev)!, draft = srv.draft?.content;
        srv.draft = null;
        const kept = draft === undefined ? null : keepDraft(draft);
        setBody(rev.content, 'reverted');
        return [200, { ok: true, content_version: srv.version, content: srv.body, draft_revision_id: kept }];
      },
      assist(f) {
        if (+f.base_version !== srv.version) return [409, { error: 'conflict' }];
        return [200, f.estimate ? { estimate: { in_low: 1, in_high: 2, out_high: 3, calls: 1 }, omitted: {} } : { text: fresh('ai'), omitted: {} }];
      },
    };
    function render() {
      const doc = template.cloneNode(true) as Document, $ = (q: string) => doc.querySelector(q)!;
      const app = $('#sw-app') as HTMLElement;
      app.dataset.version = String(srv.version);
      doc.querySelector('meta[name=csrf-token]')!.setAttribute('content', srv.token);
      doc.querySelectorAll('input[name=csrf_token]').forEach((e) => e.setAttribute('value', srv.token));
      if (srv.draft) { app.dataset.draft = String(srv.draft.v); app.dataset.draftBase = String(srv.draft.base); $('#sw-body').textContent = '\n' + srv.body; }
      else { delete app.dataset.draft; delete app.dataset.draftBase; $('#sw-body').remove(); }
      $('#sw-form [name=base_version]').setAttribute('value', String(srv.draft ? srv.draft.base : srv.version));
      $('#sw-ta').textContent = '\n' + (srv.draft ? srv.draft.content : srv.body);
      if (!srv.body) $('#sw-clear').replaceChildren();
      const list = $('#sw-vers'), li = list.querySelector('li[data-rev]')!;
      list.querySelectorAll('li[data-rev]').forEach((e) => e.remove());
      const current = srv.revs.filter((r) => !['conflict', 'draft'].includes(r.reason) && r.content === srv.body).at(-1)?.id;
      for (const r of [...srv.revs].reverse()) {
        const x = li.cloneNode(true) as HTMLElement;
        x.dataset.rev = String(r.id);
        x.toggleAttribute('data-current', r.id === current);
        x.querySelector<HTMLElement>('.sw-cmp')!.dataset.rev = String(r.id);
        list.append(x);
      }
      return '<!doctype html>' + doc.documentElement.outerHTML;
    }

    // ── 통신 ── 요청이 닿는 때와 답이 오는 때를 따로 정한다. 답만 잃을 수도, 늦게 닿을 수도 있다.
    function send(me: Screen, url: string, init: RequestInit = {}) {
      const route = new URL(url, location.href).pathname.replace(/^\/studio\/\d+\/node\/\d+/, '').slice(1), write = init.method === 'POST';
      const form = Object.fromEntries(new URLSearchParams(String(init.body ?? '')));
      const saving = write && /^(draft|edit)/.test(route), sentAt = me.restores, counts = !/status$|^assist$/.test(route);
      if (saving) me.idle = 0;
      if (now - burst.at > 1000) burst = { at: now, n: 0 };
      if (++burst.n > 100) broken ??= new Error('1초에 요청을 100번 넘게 보냈다');
      if (counts) me.busy++;
      return new Promise<object>((ok, no) => {
        let over = false;
        const done = (fn: () => void) => { if (over) return; over = true; if (counts) me.busy--; fn(); };
        const cut = () => done(() => no(new TypeError('net')));
        init.signal?.addEventListener('abort', cut);
        if (!srv.online) { tally('끊긴 요청'); later(1, cut); return; }
        const lost = chance(flaky) ? pick(['before', 'after', 'late']) : '';
        // 혼자 쓰는 씨앗에서 되돌리기의 답을 잃으면 어느 글로 바뀌었는지 화면이 알 길이 없다 — 충돌로 고르는 것이 맞다.
        const fate = solo && route.startsWith('revert') ? '' : lost;
        if (fate) tally('답 잃음 ' + fate);
        const reach = fate === 'late' ? between(30_001, 40_000) : between(1, slow);
        later(reach, () => {
          if (fate === 'before') return cut();
          let status = 200, body: string | object;
          if (!srv.session) { status = write || route.endsWith('status') ? 403 : 200; body = 'login'; }
          else if (write && form.csrf_token !== srv.token) { status = 403; body = 'csrf'; }
          else if (write) {
            const [name, rev] = route.startsWith('revert/') ? ['revert', route.slice(7)] : [route];
            since = sentAt;
            try { [status, body] = api[name]({ ...form, rev }, me); } catch (e) { broken ??= e as Error; return; }
            if (status === 409) tally('409');
            if (fate === 'late' && status === 200 && !(me === page && me.chain.has(norm(form.content ?? '')))) strayed = true;
            const { csrf_token: _, content, ...rest } = form;
            log.push(`    ${(now / 1000).toFixed(1)}초 서버 ${route}${me === page ? '' : ' (떠난 화면)'} "${content ?? ''}" ${JSON.stringify(rest)} → ${status}${fate ? ` 답 잃음(${fate})` : ''} | 판 ${srv.version} 초안 ${srv.draft?.v ?? 0}`);
          } else if (route.endsWith('status')) body = [{ id: +me.win.document.getElementById('sw-app')!.dataset.node!, status: 'drafted', content_version: srv.version }];
          else if (route.startsWith('revision/')) body = { too_large: true, old: 'x', new: 'y' };
          else body = render();
          if (!write && !/status$/.test(route)) log.push(`    ${(now / 1000).toFixed(1)}초 서버가 화면을 줌 ${route} → ${status}${fate ? ` 답 잃음(${fate})` : ''} | 판 ${srv.version} 초안 ${srv.draft?.v ?? 0}`);
          if (status === 403) tally('403');
          if (fate) return cut();
          later(between(1, slow), () => done(() => ok({
            ok: status < 400, status, text: async () => (typeof body === 'string' ? body : JSON.stringify(body)),
            json: async () => { if (typeof body === 'string') throw new SyntaxError('text'); return JSON.parse(JSON.stringify(body)); },
          })));
        });
      });
    }

    // ── 화면 ──
    let page!: Screen;
    async function open() {
      const frame = document.createElement('iframe');
      frame.width = '1200'; frame.height = '800';
      const me = { before: '', restores: 0, guard: new Map(), chain: new Set(), frame, left: null, busy: 0, idle: 0 } as unknown as Screen;
      const go = (e: Event | null, what: string) => {
        e?.preventDefault();
        if (me.left) return;
        const ask = new Event('beforeunload', { cancelable: true });
        me.win.dispatchEvent(ask);
        if (ask.defaultPrevented) { tally('이탈 확인'); return; }
        tally('떠남');
        const left = (me.left = { id: 0, gone: false });
        left.id = later(chance(0.2) ? between(5_000, 14_000) : between(1, slow), () => { log.push('  → 떠났다'); left.gone = true; if (solo) clear(); }, me);
        // 비운 뒤에 남기로 하면 본문이 달라졌으니 고르게 하는 것이 맞다 — 혼자 쓰는 씨앗에서는 떠날 때만 비운다.
        const clear = () => { if (what === 'clear' && srv.session && srv.body) setBody('', 'cleared', srv.body); };
        if (!solo) clear();
      };
      (window as unknown as { __install: unknown }).__install = (w: Window & typeof globalThis) => {
        me.win = w;
        Object.assign(w, {
          setTimeout: (fn: () => void, ms: number) => later(ms > 2 ** 31 - 1 ? 0 : ms, fn, me), // 브라우저처럼 너무 크면 바로 부른다
          clearTimeout: (id: number) => events.delete(id),
          fetch: (url: string, init: RequestInit) => send(me, url, init), confirm: () => true,
          stop: () => { if (me.left) { events.delete(me.left.id); me.left = null; tally('이동 멈춤'); } },
        });
        w.Date.now = () => now;
        w.AbortSignal.timeout = (ms) => { const c = new w.AbortController(); later(ms, () => c.abort(), me); return c.signal; };
        w.HTMLFormElement.prototype.submit = function () { go(null, new URL(this.action).pathname.split('/').at(-1)!); };
        (w as unknown as { navigation: EventTarget }).navigation.addEventListener('navigate', (e) => go(e, 'link'));
        w.addEventListener('error', (e) => { broken ??= new Error('화면 오류: ' + e.message); });
        w.addEventListener('unhandledrejection', (e) => { broken ??= new Error('화면 오류: ' + (e.reason?.stack ?? e.reason)); });
      };
      const loaded = new Promise((r) => { frame.onload = r; });
      frame.srcdoc = render().replace('<head>', '<head><script>parent.__install(window)</script>').replace('</body>', () => `<script>
        { const ta = document.getElementById('sw-ta'); parent.__watch(ta); }\n${js}</script></body>`);
      (window as unknown as { __watch: unknown }).__watch = (ta: HTMLTextAreaElement) => {
        me.ta = ta;
        me.chain.add(norm(ta.value));
        const raw = Object.getOwnPropertyDescriptor(me.win.HTMLTextAreaElement.prototype, 'value')!;
        Object.defineProperty(ta, 'value', {
          get: () => raw.get!.call(ta),
          set: (v: string) => {
            const old = raw.get!.call(ta);
            raw.set!.call(ta, v);
            if (v === old) return;
            if (!old.trim() && v !== me.before && !held(v)) broken ??= new Error(`(마) 빈 화면을 비우기 직전의 글도 서버의 글도 아닌 것으로 채웠다: "${me.before}" → "${v}"`);
            if (old.trim() && !v.trim()) me.before = old;
            if (!held(old)) broken ??= new Error(`(가) 서버에 없는 글을 화면에서 바꿨다: "${old}" → "${v}"`);
            if (!me.chain.has(norm(v))) me.chain = new Set([norm(v)]); // 쓰던 글을 되살린 것은 이어 쓴 것이다
          },
        });
      };
      document.body.append(frame);
      await loaded;
      page = me;
      nativeSet = Object.getOwnPropertyDescriptor(me.win.HTMLTextAreaElement.prototype, 'value')!.set!;
      composing = '';
    }
    let nativeSet = nativeValue.set!, composing = '', clip = '', hanging = 0, rest = 0, rub = '', slip = -1, burst = { at: 0, n: 0 }, strayed = false;
    const $ = (q: string) => page.win.document.querySelector<HTMLElement>(q);
    const $$ = (q: string) => [...page.win.document.querySelectorAll<HTMLElement>(q)];
    const text = (k: string) => $(`#sw-text i[data-k="${k}"]`)?.textContent ?? '?';
    const usable = (e: HTMLElement | null | undefined): e is HTMLElement => !!e && !e.closest('[hidden]') && !(e as HTMLButtonElement).disabled;
    const label = () => $('#sw-save')!.dataset.s!;
    const button = (k: string, root = '#sw-app') => $$(`${root} button`).filter((b) => usable(b) && b.textContent === text(k)).at(-1);
    const editable = () => usable(page.ta) && !page.ta.readOnly;
    const quiet = () => srv.online && srv.session && !page.left && label() !== 'conflict' && !held(page.ta.value);

    async function check() {
      await settle();
      if (composing && !usable(page.ta)) { composing = ''; page.ta.dispatchEvent(new page.win.Event('blur')); await settle(); }
      if (broken) throw Object.assign(broken, { found: true });
      if (!quiet()) page.idle = 0;
      const kind = label();
      if (solo && !strayed && kind === 'conflict') bad('(라) 혼자 쓰는데 충돌이 났다');
      if (['empty', 'blank'].includes(kind) && page.ta.value.trim()) bad(`(나) 글이 있는데 "${kind}"로 보인다: "${page.ta.value}"`);
      if (['ok', 'draft'].includes(kind) && !held(page.ta.value)) bad(`(나) "${kind}"로 보이는데 서버에 없다: "${page.ta.value}"`);
      if (page.left?.gone) {
        if (!held(page.ta.value)) bad(`(가) 서버에 없는 글을 두고 떠났다: "${page.ta.value}"`);
        if (srv.draft && srv.draft.base !== srv.version) strayed = true;
        page.frame.remove();
        for (const [id, e] of events) if (e.page === page) events.delete(id);
        if (!srv.session) login();
        srv.online = true;
        await open();
        await settle();
      }
    }
    async function pass(ms: number) {
      const until = now + ms;
      for (;;) {
        let id = 0, at = until;
        for (const [k, e] of events) if (e.at < at || (e.at === at && !id)) { id = k; at = e.at; }
        if (at > now) {
          if (!page.busy && quiet()) { page.idle += at - now; if (page.idle > 20_100) bad(`(다) 저장 안 된 글을 ${Math.round(page.idle / 1000)}초 동안 보내지 않았다: "${page.ta.value}" [${label()}]`); }
          else if (!page.busy) page.idle = 0;
          now = at;
        }
        if (!id) return;
        const e = events.get(id)!;
        events.delete(id);
        e.fn();
        await check();
      }
    }
    /** `rubbing` 은 지우개를 누르고 있기 시작할 때의 글 — 끝까지 지우면 그 글이 비우기 직전의 글이다. */
    function write(v: string, rubbing?: string) {
      if (value().trim() && !v.trim()) page.before = rubbing ?? value();
      nativeSet.call(page.ta, v);
      page.chain.add(norm(v));
      page.ta.setSelectionRange(v.length, v.length);
      page.ta.dispatchEvent(new page.win.InputEvent('input', { bubbles: true, inputType: rubbing === undefined ? 'insertText' : 'deleteContentBackward' }));
    }
    function login() { srv.session = true; srv.token = fresh('k'); }
    const value = () => page.ta.value;

    // ── 행동 ── 할 수 없으면 거짓을 준다.
    const acts: [number, string, () => boolean | void][] = [
      [14, '쓰기', () => { if (!editable() || composing) return false; write(value() + ' ' + fresh()); }],
      [3, '새 문단', () => { if (!editable() || composing) return false; write(value() + '\n\n' + fresh()); }],
      [4, '쓰고 기다리기', () => { if (!editable() || composing) return false; write(value() + ' ' + fresh()); rest = 25_000; }],
      [3, '계속 치기', () => { if (!editable() || composing) return false; hanging = between(5, 60); }],
      [4, '조합 시작', () => { if (!editable() || composing) return false; page.ta.dispatchEvent(new page.win.CompositionEvent('compositionstart')); composing = fresh('ㅎ'); write(value() + composing); }],
      [4, '조합 끝', () => { if (!composing) return false; composing = ''; page.ta.dispatchEvent(new page.win.CompositionEvent('compositionend')); }],
      [4, '다 지우기', () => { if (!editable() || composing || !value()) return false; clip = value(); write(''); }],
      [2, '지우개 누르고 있기', () => { if (!editable() || composing || !value().trim()) return false; rub = value(); }],
      [3, '전체를 고른 채 잘못 치고 되살리기', () => { if (!editable() || composing || !value().trim()) return false; slip = pick([0, between(0, 900), 998, 999, 1000, 1001]); }],
      [4, '붙여넣기', () => { if (!editable() || composing || !clip) return false; write(value() + clip + ' ' + fresh()); }],
      [2, '확정한 글로 되돌려 쓰기', () => { if (!editable() || composing || !srv.body) return false; write(srv.body); }],
      [10, '잠깐', () => {}],
      [2, '끊김', () => { if (!srv.online) return false; srv.online = false; }],
      [0.3, '오래 끊김', () => { srv.online = false; rest = 900_000; }],
      [6, '이어짐', () => { if (srv.online) return false; srv.online = true; if (chance(0.5)) page.win.dispatchEvent(new page.win.Event('online')); }],
      [3, '로그인 풀림', () => { if (!srv.session) return false; srv.session = false; }],
      [6, '다시 로그인', () => { if (srv.session) return false; login(); page.win.dispatchEvent(new page.win.Event('focus')); }],
      [1, '로그인이 바뀜', () => { if (!srv.session) return false; login(); }],
      [3, '다른 탭 확정', () => { if (solo) return false; api.edit({ content: fresh('o'), base_version: String(srv.version), draft_version: chance(0.5) ? String(srv.draft?.v ?? 0) : '0' }, null); }],
      [3, '다른 탭 초안', () => { if (solo) return false; api.draft({ content: fresh('p'), base_version: String(srv.version), draft_version: String(srv.draft?.v ?? 0) }, null); }],
      [3, '⌘S', () => { page.win.document.dispatchEvent(new page.win.KeyboardEvent('keydown', { key: 's', metaKey: true })); }],
      [1, '창 숨김', () => { const d = page.win.document; for (const hidden of [true, false]) { Object.defineProperty(d, 'hidden', { value: hidden, configurable: true }); d.dispatchEvent(new page.win.Event('visibilitychange')); } }],
      [5, '확정', () => { const b = $('#sw-confirm'); if (!usable(b)) return false; b.click(); }],
      [8, '상태 단추', () => { const b = $('#sw-save button'); if (!usable(b)) return false; 
        const was = label(), before = page.before;
        tally('단추 ' + was);
        if (was === 'empty' && !page.ta.readOnly) { page.restores++; if (srv.draft) page.guard.set(norm(srv.draft.content), page.restores); }
        b.click();
        if (was === 'empty' && !page.ta.readOnly) { tally('되살림'); if (value() !== before) bad(`(마) 비우기 직전의 글 "${before}" 대신 "${value()}"를 되살렸다`); }
      }],
      [4, '버전 비교', () => { const b = pick($$('#sw-vers .sw-cmp')); if (!b) return false; b.click(); }],
      [6, '되돌리기', () => { const b = button('revert') ?? button('undo_revert'); if (!b) return false; b.click(); }],
      [8, '새 글 불러오기', () => { const b = button('load'); if (!b) return false; b.click(); }],
      [4, 'AI 고르기', () => {
        if (!editable() || composing || !value().trim()) return false;
        page.ta.focus();
        page.ta.setSelectionRange(0, Math.min(3, value().length));
        page.win.document.dispatchEvent(new page.win.Event('selectionchange'));
        const b = pick($$('.tool[data-tool=polish], .nc[data-tool=continue]').filter(usable));
        if (!b) return false;
        b.click();
      }],
      [10, 'AI 만들기', () => { const b = $('#sw-go'); if (!usable(b)) return false; b.click(); }],
      [10, 'AI 적용', () => { const b = $('#sw-ok'); if (!usable(b)) return false; b.click(); }],
      [2, 'Esc', () => { page.win.document.dispatchEvent(new page.win.KeyboardEvent('keydown', { key: 'Escape' })); }],
      [4, '충돌 나중에', () => { const b = button('cf_later'); if (!b) return false; b.click(); }],
      [9, '충돌 풀기', () => {
        const b = button('cf_save');
        if (!b) return false;
        $$('.sw-merge fieldset').forEach((f) => { pick([...f.querySelectorAll('input')]).checked = true; });
        b.click();
      }],
      [2, '승인', () => { const b = $('#sw-acts form.sw-act button'); if (!usable(b)) return false; b.click(); }],
      [2, '본문 비우기', () => { const b = $('#sw-clear button'); if (!usable(b)) return false; b.click(); }],
      [2, '다른 절로', () => { const b = $('#sw-eps a'); if (!b) return false; b.click(); }],
      [9, '여기서 계속 쓰기', () => { const b = button('keep_writing'); if (!b) return false; b.click(); }],
    ];
    for (const x of acts) x[0] *= pick([0.2, 1, 1, 4]); // 씨앗마다 다른 행동에 치우친다 — 드문 순서가 더 나온다
    // 넷 중 하나는 쓰기만 하는 사람이다 — 저장을 부르는 단추를 거의 누르지 않아야 저절로 되는 저장이 드러난다. 연결은 두고 로그인만 오간다.
    if (seed % 4 === 1) for (const x of acts) if (/^(⌘S|창 숨김|확정$|상태 단추|버전 비교|승인|본문 비우기|다른 절로|끊김|오래 끊김|AI)/.test(x[1])) x[0] *= 0.05;
    const total = acts.reduce((n, x) => n + x[0], 0);

    try {
      if (chance(0.8)) { setBody(fresh('b') + '\n\n' + fresh('b'), 'edited'); }
      if (chance(0.3)) { srv.draft = { v: ++seq, base: srv.version, content: fresh('d') }; if (!solo && chance(0.5)) setBody(fresh('b'), 'edited'); }
      await open();
      await check();
      for (let i = 0; i < steps; i++) {
        const was = value();
        for (let tries = 0; tries < 6; tries++) { // 지금 할 수 있는 행동이 나올 때까지
          let n = rnd() * total, act = acts[0];
          for (const x of acts) { n -= x[0]; if (n < 0) { act = x; break; } }
          if (act[2]() === false) continue;
          tally(act[1]);
          log.push(`${(now / 1000).toFixed(1)}초 ${act[1]}${value() !== was ? ` "${value()}"` : ''} [${label()}]`);
          await check();
          break;
        }
        for (; hanging > 0; hanging--) { if (editable()) write(value() + '.' + fresh('')); await pass(between(100, 900)); }
        if (slip >= 0) {
          write(fresh('a'));
          await pass(slip);
          slip = -1;
          if (editable() && !composing && value().trim()) {
            write('');
            await check();
            await pass(pick([0, between(0, 900)]));
            if (label() === 'empty') acts.find((x) => x[1] === '상태 단추')![2]();
            await check();
          }
        }
        if (rub) {
          const cut = Math.ceil(rub.length / between(3, 30)), here = page; // 새로 연 화면의 글은 지우던 글이 아니다
          while (page === here && editable() && value()) { write(value().slice(0, -cut), rub); await pass(between(30, 300)); }
          rub = '';
          await pass(1_000); // 다음 지우기와 이어지지 않게
        }
        await pass(rest);
        rest = 0;
        await pass(pick([0, 30, between(0, 1500), between(0, 6000), chance(0.2) ? between(10_000, 45_000) : 0]));
      }
      // 모두 나은 뒤에는 저장돼 있다.
      srv.online = true;
      if (!srv.session) { login(); page.win.dispatchEvent(new page.win.Event('focus')); }
      if (composing) { composing = ''; page.ta.dispatchEvent(new page.win.CompositionEvent('compositionend')); }
      await pass(120_000);
      tally('끝 ' + label());
    } catch (e) {
      const err = e as Error & { found?: boolean };
      failures.push({ seed, why: err.found ? err.message : String(err.stack), log });
    }
    page?.frame.remove();
  }

  for (let s = first; s < first + seeds && failures.length < 20; s++) await run(s);
  return { failures, count };
}

test.describe('한 화면 집필 — 무작위 순서', () => {
  test.use({ storageState: ADMIN_STATE });

  /** 진짜 서버가 그린 화면. 초안과 본문이 모두 있는 상태로 받아 틀로 쓴다. */
  async function screen(page: Page) {
    const post = async (to: string, form: Record<string, string>) => {
      const csrf_token = (await (await page.request.get('/studio/new')).text()).match(/name="csrf_token" value="([^"]+)"/)![1];
      return page.request.post(to, { form: { csrf_token, ...form }, headers: { accept: 'application/json', 'x-requested-with': 'fetch' } });
    };
    const pid = (await post('/studio', { title: `E2E무작위 ${uniq()}`, kind: 'fiction', model_preset: 'local' })).url().match(/\/studio\/(\d+)/)![1];
    await post(`/studio/${pid}/outline/add`, { kind: 'chapter', title: '장' });
    const parent_id = (await (await page.request.get(`/studio/${pid}/outline`)).text()).match(/name="parent_id" value="(\d+)"/)![1];
    for (const title of ['절 1', '절 2']) await post(`/studio/${pid}/outline/add`, { kind: 'section', parent_id, title });
    const [{ id }] = await (await page.request.get(`/studio/${pid}/outline/status`)).json();
    const url = `/studio/${pid}/node/${id}`;
    await post(`${url}/edit`, { content: '본문', base_version: '0' });
    await post(`${url}/draft`, { content: '초안', base_version: '1', draft_version: '0' });
    const html = await (await page.request.get(url)).text();
    return html.replace(/<script\b[\s\S]*?<\/script>|<link\b[^>]*>|<style\b[\s\S]*?<\/style>/g, '');
  }

  test('어떤 순서로도 글을 잃지 않고, 저장이 멈추지 않는다', async ({ page }) => {
    test.setTimeout(ONE || SEEDS <= 1000 ? 120_000 : 0);
    const html = await screen(page);
    await page.route('**/*', (r) => r.fulfill({ contentType: 'text/html', body: '<!doctype html><body></body>' }));
    await page.goto('/model');
    const { failures, count } = await page.evaluate(explore, { html, js: fs.readFileSync(path.join(STATIC, 'studio-frame.js'), 'utf8') + '\n' + fs.readFileSync(FILE, 'utf8'), first: FIRST, seeds: SEEDS, steps: STEPS });
    const report = failures.map((f) => `\n씨앗 ${f.seed}: ${f.why}\n${f.log.map((x) => '    ' + x).join('\n')}`).join('\n');
    if (process.env.STUDIO_SEEDS || ONE) console.log(JSON.stringify(count), report);
    expect(failures.length, `씨앗 ${FIRST}~${FIRST + SEEDS - 1} 중 실패${report}`).toBe(0);
    // 시험이 비어 있지 않은지 — 어려운 자리에 실제로 들렀다.
    if (!ONE) for (const k of ['단추 empty', '단추 fail', '단추 conflict', '되살림', '전체를 고른 채 잘못 치고 되살리기', '지우개 누르고 있기', '충돌 풀기', '충돌 나중에', '되돌리기', '새 글 불러오기', 'AI 적용', '떠남', '403', '409', '답 잃음 after', '답 잃음 late']) expect(count[k] ?? 0, k).toBeGreaterThan(0);
  });
});
