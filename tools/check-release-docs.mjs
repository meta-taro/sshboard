#!/usr/bin/env node
// **版を出す前に、README と配布ページが出す版に追いついているかを確かめる。**
//
//   node tools/check-release-docs.mjs
//
// 「覚えていたら見る」にしないための検査です。外れていたら 1 で終わり、
// `release.yml` はそこで止まります（束ねる前に落ちるので、古い文書のまま版は出ません）。
//
// 見るもの
// 1. 版数 —— Cargo.toml・tauri.conf.json・package.json・server.json と、CHANGELOG のいちばん上の見出し
// 2. ダウンロードの行き先 —— README と配布ページに、別の版へ固定した `releases/download/v…` が無いこと
// 3. 入れ方 —— release.yml が束ねる OS ごとに、README（英・日）と配布ページに入れ方があること
// 4. 機能の説明と画面の写真 —— CHANGELOG の版が「足したこと」「変わったこと」を持つなら、
//    前の版のタグから README（英・日）と site/ が変わっていること。「（画面）」の付く節なら
//    site/shots/ の写真も。**直さないなら、その版の項目に理由を書く**：
//      <!-- 文書はそのまま: 理由 -->   <!-- 写真はそのまま: 理由 -->
// 5. README と配布ページが出している画像が、どれも在ること
//
// 文の中身が正しいかまでは読めません。ここで止めるのは「直し忘れ」と「黙って古いまま」です。
import { execFileSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { dirname, join, posix } from 'node:path';
import { fileURLToPath } from 'node:url';

const HEADING = /^## (\d+\.\d+\.\d+) — .*$/m;

/** CHANGELOG のいちばん上の版の見出しと、次の見出しまでの本文。 */
export function topEntry(changelog) {
	const match = HEADING.exec(changelog);
	if (!match) return null;
	const rest = changelog.slice(match.index + match[0].length);
	const next = rest.search(/^## /m);
	return { version: match[1], body: next === -1 ? rest : rest.slice(0, next) };
}

/** 版数の刻印が全部そろっていて、CHANGELOG のいちばん上がその版であること。 */
export function checkVersions({ version, stamps, changelog }) {
	const errors = [];
	for (const [file, found] of Object.entries(stamps)) {
		for (const v of found) {
			if (v !== version) errors.push(`${file}：版が ${v} のままです（出す版は ${version}）`);
		}
	}
	const entry = topEntry(changelog);
	if (!entry || entry.version !== version) {
		errors.push(
			`CHANGELOG.md：いちばん上の見出しが ${entry ? entry.version : '見つからない'} です。「## ${version} — …」を足してください`
		);
	}
	return errors;
}

/** 別の版へ固定したダウンロードの行き先（releases/download/vX・releases/tag/vX）を断る。 */
export function checkPinnedDownloads({ version, files }) {
	const errors = [];
	const pinned = /releases\/(?:download|tag)\/v(\d+\.\d+\.\d+)/g;
	for (const [file, text] of Object.entries(files)) {
		for (const m of text.matchAll(pinned)) {
			if (m[1] !== version) {
				errors.push(`${file}：ダウンロードの行き先が v${m[1]} に固定されています（releases/latest にしてください）`);
			}
		}
	}
	return errors;
}

/** release.yml が束ねる OS と、入れ方の説明に出てくるはずの語。 */
const INSTALL_WORDS = [
	{ runner: /\bmacos-/, words: ['macOS'] },
	{ runner: /\bwindows-/, words: ['Windows'] },
	{ runner: /\bubuntu-/, words: ['AppImage', '.deb'] }
];

/** release.yml の行列にある OS ごとに、README と配布ページに入れ方が書いてあること。 */
export function checkInstallSteps({ releaseYml, files }) {
	const errors = [];
	const osLine = /^\s*os:\s*\[(.*)\]/m.exec(releaseYml);
	const runners = osLine ? osLine[1] : '';
	for (const { runner, words } of INSTALL_WORDS) {
		if (!runner.test(runners)) continue;
		for (const [file, text] of Object.entries(files)) {
			for (const word of words) {
				if (!text.includes(word)) {
					errors.push(`${file}：配る OS の入れ方に「${word}」が出てきません（release.yml は束ねています）`);
				}
			}
		}
	}
	return errors;
}

/** 「<!-- 文書はそのまま: 理由 -->」の理由。書いていない・空なら null。 */
function stated(body, label) {
	const m = new RegExp(`<!--\\s*${label}:\\s*(.*?)\\s*-->`).exec(body);
	return m && m[1].length > 0 ? m[1] : null;
}

/** 機能を足した・変えた版なら、README（英・日）・配布ページ・（画面なら）写真が直っていること。 */
export function checkDocsFollowed({ entry, changed }) {
	const headings = [...entry.body.matchAll(/^### (足したこと|変わったこと)(.*)$/gm)];
	if (headings.length === 0) return [];
	const errors = [];
	const touched = (prefix) => changed.some((f) => f === prefix || f.startsWith(prefix));

	if (!stated(entry.body, '文書はそのまま')) {
		for (const doc of ['README.md', 'README.ja.md', 'site/']) {
			if (!touched(doc)) {
				errors.push(
					`${doc}：${entry.version} は機能を足す・変える版ですが、前の版から直っていません` +
						'（直さないなら CHANGELOG のその版に「<!-- 文書はそのまま: 理由 -->」）'
				);
			}
		}
	}
	const screens = headings.some((h) => h[2].includes('画面'));
	if (screens && !stated(entry.body, '写真はそのまま') && !touched('site/shots/')) {
		errors.push(
			`site/shots/：${entry.version} は画面を足す・変える版ですが、写真が撮り直されていません` +
				'（撮り直さないなら「<!-- 写真はそのまま: 理由 -->」）'
		);
	}
	return errors;
}

/**
 * git に置かず、配布ページを出すときに写す画像と、その写し元（`pages.yml` と同じ並び）。
 * 写しは手元にだけ残るので、写しではなく写し元が在るかで見る。
 */
const COPIED_IN = { 'site/icon.png': 'apps/desktop/src-tauri/icons/icon.png' };

/** README と配布ページが出している画像が在ること。site/ の中の相対の道は site/ から辿る。 */
export function checkImagesExist({ files, exists }) {
	const errors = [];
	const refs = /!\[[^\]]*\]\(([^)\s]+)\)|<img\b[^>]*\bsrc="([^"]+)"/g;
	for (const [file, text] of Object.entries(files)) {
		for (const m of text.matchAll(refs)) {
			const src = m[1] ?? m[2];
			if (/^(https?:|data:)/.test(src)) continue;
			const path = posix.normalize(posix.join(posix.dirname(file), src));
			const there = COPIED_IN[path] ? exists(COPIED_IN[path]) : exists(path);
			if (!there) errors.push(`${file}：画像 ${path} がありません`);
		}
	}
	return errors;
}

// ── ここから下は、実際のリポを読んで上の検査に渡すだけ ──

function read(root, file) {
	return readFileSync(join(root, file), 'utf8');
}

function versionsIn(text, pattern) {
	return [...text.matchAll(pattern)].map((m) => m[1]);
}

function siteText(root) {
	return readdirSync(join(root, 'site'))
		.filter((f) => /\.(html|js)$/.test(f))
		.map((f) => read(root, `site/${f}`))
		.join('\n');
}

/** 前の版のタグから変わったファイル。タグが 1 つも無ければ null（直したかは見ない）。 */
function changedSincePreviousTag(root, version) {
	const git = (...args) => execFileSync('git', args, { cwd: root, encoding: 'utf8' }).trim();
	let previous;
	try {
		previous = git('describe', '--tags', '--abbrev=0', '--match', 'v*', '--exclude', `v${version}`, 'HEAD');
	} catch {
		return null;
	}
	return { previous, files: git('diff', '--name-only', `${previous}..HEAD`).split('\n').filter(Boolean) };
}

function main() {
	const root = join(dirname(fileURLToPath(import.meta.url)), '..');
	const version = /^version = "(.+)"/m.exec(read(root, 'Cargo.toml'))[1];
	const changelog = read(root, 'CHANGELOG.md');
	const readmes = { 'README.md': read(root, 'README.md'), 'README.ja.md': read(root, 'README.ja.md') };
	const site = siteText(root);

	const errors = [
		...checkVersions({
			version,
			changelog,
			stamps: {
				'server.json': versionsIn(read(root, 'server.json'), /"version":\s*"([^"]+)"/g),
				'apps/desktop/src-tauri/tauri.conf.json': versionsIn(
					read(root, 'apps/desktop/src-tauri/tauri.conf.json'),
					/^\s{2}"version":\s*"([^"]+)"/gm
				),
				'apps/desktop/package.json': versionsIn(read(root, 'apps/desktop/package.json'), /^\s{2}"version":\s*"([^"]+)"/gm)
			}
		}),
		...checkPinnedDownloads({ version, files: { ...readmes, 'site/': site } }),
		...checkInstallSteps({ releaseYml: read(root, '.github/workflows/release.yml'), files: { ...readmes, 'site/': site } }),
		...checkImagesExist({
			files: { ...readmes, 'site/index.html': read(root, 'site/index.html') },
			exists: (p) => existsSync(join(root, p))
		})
	];

	const entry = topEntry(changelog);
	const since = changedSincePreviousTag(root, version);
	if (entry && since) errors.push(...checkDocsFollowed({ entry, changed: since.files }));

	const base = since ? `（前の版 ${since.previous} から）` : '（前の版のタグが無いので、直したかは見ていません）';
	if (errors.length > 0) {
		console.error(`README と配布ページが ${version} に追いついていません${base}：`);
		for (const e of errors) console.error(`- ${e}`);
		process.exit(1);
	}
	console.log(`README と配布ページは ${version} に追いついています${base}`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main();
