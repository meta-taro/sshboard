// 版を出す前に、README と配布ページが出す版に追いついているかの検査（tools/check-release-docs.mjs）。
// node --test tools/check-release-docs.test.mjs で走ります（依存なし）。
import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
	topEntry,
	checkVersions,
	checkPinnedDownloads,
	checkInstallSteps,
	checkDocsFollowed,
	checkImagesExist
} from './check-release-docs.mjs';

const CHANGELOG = `# 変更履歴

## 1.2.3 — 新しい版

### 足したこと（画面）

- 何か

## 1.2.2 — 前の版

- 前
`;

test('the top changelog entry is read with its version and body', () => {
	const entry = topEntry(CHANGELOG);
	assert.equal(entry.version, '1.2.3');
	assert.match(entry.body, /### 足したこと（画面）/);
	assert.doesNotMatch(entry.body, /前の版/);
});

test('every version stamp must match the one being released', () => {
	assert.deepEqual(
		checkVersions({
			version: '1.2.3',
			stamps: { 'server.json': ['1.2.3', '1.2.3'], 'package.json': ['1.2.3'] },
			changelog: CHANGELOG
		}),
		[]
	);
	const errors = checkVersions({
		version: '1.2.4',
		stamps: { 'server.json': ['1.2.4', '1.2.3'] },
		changelog: CHANGELOG
	});
	assert.equal(errors.length, 2);
	assert.match(errors[0], /server\.json.*1\.2\.3/);
	assert.match(errors[1], /CHANGELOG/);
});

test('a download link pinned to another version is refused; the latest link is fine', () => {
	const ok = 'see https://github.com/o/r/releases/latest and releases/download/v1.2.3/x.dmg';
	assert.deepEqual(checkPinnedDownloads({ version: '1.2.3', files: { 'README.md': ok } }), []);
	const errors = checkPinnedDownloads({
		version: '1.2.3',
		files: { 'README.md': 'get https://github.com/o/r/releases/download/v1.2.1/x.dmg' }
	});
	assert.equal(errors.length, 1);
	assert.match(errors[0], /README\.md.*v1\.2\.1/);
});

test('every OS the release builds must have install steps in each README and on the site', () => {
	const releaseYml = 'os: [macos-latest, windows-latest, ubuntu-22.04]';
	const full = 'macOS .dmg, Windows setup.exe, Linux AppImage and .deb';
	assert.deepEqual(
		checkInstallSteps({ releaseYml, files: { 'README.md': full, 'site/': full } }),
		[]
	);
	const errors = checkInstallSteps({
		releaseYml,
		files: { 'README.md': full, 'site/': 'macOS and Windows only' }
	});
	assert.deepEqual(
		errors.map((e) => e.split('：')[0]),
		['site/', 'site/']
	);
	assert.match(errors.join('\n'), /AppImage/);
	assert.match(errors.join('\n'), /\.deb/);
});

test('a release that adds or changes things must touch both READMEs, the site and the screenshots', () => {
	const entry = topEntry(CHANGELOG);
	const touched = ['README.md', 'README.ja.md', 'site/i18n.js', 'site/shots/en/files.png'];
	assert.deepEqual(checkDocsFollowed({ entry, changed: touched }), []);

	const errors = checkDocsFollowed({ entry, changed: ['crates/x.rs'] });
	assert.equal(errors.length, 4);
	assert.match(errors.join('\n'), /README\.md/);
	assert.match(errors.join('\n'), /README\.ja\.md/);
	assert.match(errors.join('\n'), /site\//);
	assert.match(errors.join('\n'), /site\/shots\//);
});

test('a stated reason lets the docs or the screenshots stay as they are', () => {
	const entry = topEntry(
		CHANGELOG.replace(
			'- 何か',
			'- 何か\n\n<!-- 文書はそのまま: 中の作りだけ -->\n<!-- 写真はそのまま: 見た目は変わらない -->'
		)
	);
	assert.deepEqual(checkDocsFollowed({ entry, changed: [] }), []);
	const empty = topEntry(CHANGELOG.replace('- 何か', '- 何か\n<!-- 文書はそのまま: -->'));
	assert.ok(checkDocsFollowed({ entry: empty, changed: [] }).length > 0, '理由が空なら通さない');
});

test('fix-only releases do not demand doc changes, and screenshots only for screen changes', () => {
	const fixOnly = topEntry('## 1.0.1 — 直した\n\n### 直したこと\n\n- 何か\n');
	assert.deepEqual(checkDocsFollowed({ entry: fixOnly, changed: [] }), []);
	const notScreen = topEntry('## 1.0.1 — 足した\n\n### 足したこと（MCP）\n\n- 何か\n');
	const errors = checkDocsFollowed({ entry: notScreen, changed: [] });
	assert.equal(errors.length, 3, '写真は求めない');
});

test('every image the READMEs and the site show must exist', () => {
	const files = {
		'README.md': '![a](site/shots/en/a.png)',
		'site/index.html': '<img id="x" src="./shots/en/b.png">'
	};
	const exists = (p) => p === 'site/shots/en/a.png';
	const errors = checkImagesExist({ files, exists });
	assert.equal(errors.length, 1);
	assert.match(errors[0], /site\/shots\/en\/b\.png/);
});

test('an image the site copies in when it is published counts as there if its source is', () => {
	// site/icon.png は git に無く、配布ページを出すときにアプリのアイコンから写す（pages.yml）。
	// 手元に写しが残っていると通り、まっさらな checkout では落ちていた（v0.1.78 を止めた）。
	const files = { 'site/index.html': '<img src="./icon.png">' };
	const exists = (p) => p === 'apps/desktop/src-tauri/icons/icon.png';
	assert.deepEqual(checkImagesExist({ files, exists }), []);
	assert.equal(checkImagesExist({ files, exists: () => false }).length, 1, '写す元も無ければ落とす');
});
