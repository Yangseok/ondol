#!/usr/bin/env node
/**
 * 트랙 A 테마 Tailwind 정적 빌드 (D-116).
 *
 *   cd themes && npm install   # 최초 1회
 *   npm run build              # src/input.css 가 있는 모든 테마 빌드
 *   node build.mjs shop        # 특정 테마만
 *   node build.mjs shop --watch
 *
 * 산출물 themes/<id>/assets/style.css 는 **커밋한다** — 서버(D-066)와 테마 zip 핫스왑은
 * 빌드 없이 정적 CSS만 서빙하므로, 런타임에는 node 가 전혀 필요 없다.
 * 테마를 수정할 때만 이 빌드를 다시 돌린다.
 */
import { execFileSync } from 'node:child_process';
import { existsSync, readdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const watch = args.includes('--watch');
const only = args.find((a) => !a.startsWith('--'));

const themes = readdirSync(root, { withFileTypes: true })
  .filter((e) => e.isDirectory() && existsSync(join(root, e.name, 'src', 'input.css')))
  .map((e) => e.name)
  .filter((id) => !only || id === only);

if (themes.length === 0) {
  console.error(only ? `src/input.css 가 없습니다: themes/${only}/` : 'src/input.css 를 가진 테마가 없습니다.');
  process.exit(1);
}
if (watch && themes.length > 1) {
  console.error('--watch 는 테마 하나만 지정하세요: node build.mjs <id> --watch');
  process.exit(1);
}

for (const id of themes) {
  const cli = join(root, 'node_modules', '.bin', 'tailwindcss');
  const out = join(root, id, 'assets', 'style.css');
  console.log(`▸ ${id} → ${id}/assets/style.css`);
  execFileSync(
    cli,
    ['-c', join(root, 'tailwind.config.js'), '-i', join(root, id, 'src', 'input.css'), '-o', out, '--minify', ...(watch ? ['--watch'] : [])],
    { stdio: 'inherit', env: { ...process.env, THEME: id }, cwd: root },
  );
}
