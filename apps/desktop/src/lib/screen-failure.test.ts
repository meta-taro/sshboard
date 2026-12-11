/**
 * **画面に出る失敗の文は、いつも表示の言語で出る**（Issue #35）。
 *
 * ファイル操作や端末の操作が失敗すると、赤い帯に実行体の日本語の文がそのまま出ていました。
 * 英語やドイツ語の画面でも日本語で、AI に向けた書き方（強調の記号・ツール名）も混ざります。
 *
 * 実行体は文ではなく符丁（`code`）と値を返し、文はここで組みます。
 */
import { describe, expect, test } from 'vitest';

import { LOCALES } from '$lib/i18n/locales';
import { CATALOGS, FALLBACK } from '$lib/i18n/messages';

// 実行体が返す符丁は、実行体のソースから拾います（**手で写した一覧は、片方だけ増える**）。
// 符丁を作る所は 2 枚に分かれています（エンジンの断り・このアプリの中で起きる断り）。
import engineSide from '../../src-tauri/src/screen_failure.rs?raw';
import appSide from '../../src-tauri/src/screen_failure_app.rs?raw';

const rustSource = `${engineSide}\n${appSide}`;

import { isScreenFailure, shownFailure, type ScreenFailure, type Translate } from './screen-failure';

/** その言語で引く口。訳が無ければ英語へ落ちる（画面と同じ）。 */
function translator(locale: string): Translate {
	return (key, vars) => {
		const template: string = CATALOGS[locale]?.[key] ?? FALLBACK[key] ?? key;
		return Object.entries(vars ?? {}).reduce(
			(text, [name, value]) => text.replaceAll(`{${name}}`, String(value)),
			template
		);
	};
}

const en = translator('en');
const ja = translator('ja');

/**
 * 実行体に書かれた符丁。`Self::of("…")` / `with_detail("…")` / `at("…")` / `about("…")` と、
 * 握っている側ごとに分けた 2 つ（`"consoleHeldBy…"`）、手元の失敗の言い換え（`local_as("…")`）。
 */
function codesInRust(): string[] {
	const made = [...rustSource.matchAll(/Self::(?:of|with_detail|at|about)\(\s*"([A-Za-z]+)"/g)];
	const heldBy = [...rustSource.matchAll(/^\s*"(consoleHeldBy[A-Za-z]+)"$/gm)];
	const retold = [...rustSource.matchAll(/local_as\(\s*"([A-Za-z]+)"/g)];
	return [...new Set([...made, ...heldBy, ...retold].map((hit) => hit[1]))].sort();
}

/** 値をひととおり入れた失敗。**どの符丁でも、差し込みが埋まるように。** */
function failureOf(code: string, more: Partial<ScreenFailure> = {}): ScreenFailure {
	return {
		code,
		path: '/srv/app/app.conf',
		item: null,
		id: 'test-a',
		count: 2,
		limit: 4,
		detail: null,
		...more
	};
}

/** AI に向けた書き方。**MCP のツール名はどれも `snake_case`** です。 */
const TOOL_NAME = /[a-z]+_[a-z_]+/;

describe('実行体が返す符丁', () => {
	test('finds the codes the backend actually sends', () => {
		// **この拾い方が空振りしていないこと。**空なら、下の検査は全部素通りします。
		const codes = codesInRust();

		expect(codes.length).toBeGreaterThanOrEqual(20);
		expect(codes).toContain('consoleAmbiguous');
		expect(codes).toContain('consoleHeldByAi');
		expect(codes).toContain('consoleHeldByPerson');
		expect(codes).toContain('noSuchPath');
		expect(codes).toContain('other');
	});

	test('finds the codes for connections, proposals, checks and away approval too', () => {
		// Issue #38。**2 枚目のソースと、新しい作り方（`about`・`local_as`）も拾えていること。**
		const codes = codesInRust();

		expect(codes.length).toBeGreaterThanOrEqual(60);
		for (const code of [
			'duplicateId',
			'connectionsIo',
			'secretStore',
			'bundleWrongPassphrase',
			'sshConfigMissing',
			'remoteCodeMismatch',
			'grantTooLong',
			'checkProposalChanged',
			'operationExists',
			'unknownCheck',
			'serverSilent',
			'localUnwritable'
		]) {
			expect(codes, code).toContain(code);
		}
	});

	test('has a sentence for every code, in every language', () => {
		const missing: string[] = [];
		for (const code of codesInRust()) {
			for (const locale of LOCALES) {
				const t = translator(locale.code);
				// 知らない符丁は「うまくいきませんでした」へ落ちる。**`other` 以外で落ちたら、文の入れ忘れ。**
				const fellBack = shownFailure(failureOf(code), t).text === t('fail.other');
				if (fellBack && code !== 'other') missing.push(`${locale.code}: ${code}`);
			}
		}
		expect(missing, `文が無い: ${missing.join(' / ')}`).toEqual([]);
	});

	test('renders every code in English and Japanese without AI-facing writing', () => {
		for (const code of codesInRust()) {
			for (const [name, t] of [
				['en', en],
				['ja', ja]
			] as const) {
				const text = shownFailure(failureOf(code, { path: 'PATH', id: 'ID' }), t).text;

				expect(text.trim(), `${name}: ${code} が空`).not.toBe('');
				expect(text, `${name}: ${code} に強調の記号`).not.toContain('**');
				expect(text, `${name}: ${code} にツール名`).not.toMatch(TOOL_NAME);
				expect(text, `${name}: ${code} に MCP`).not.toContain('MCP');
				expect(text, `${name}: ${code} の差し込みが残っている`).not.toMatch(/\{[a-z]+\}/i);
				expect(text, `${name}: ${code} に鍵がそのまま`).not.toContain('fail.');
			}
		}
	});

	test('the Japanese sentence differs from the English one', () => {
		// **英語へ落ちているだけ、を見逃さない。**
		for (const code of codesInRust()) {
			const failure = failureOf(code);
			expect(shownFailure(failure, ja).text, code).not.toBe(shownFailure(failure, en).text);
		}
	});

	test('no failure sentence in any language names a tool or uses Markdown', () => {
		const leaking: string[] = [];
		let seen = 0;
		for (const [locale, catalog] of Object.entries(CATALOGS)) {
			for (const [key, value] of Object.entries(catalog)) {
				if (!key.startsWith('fail.')) continue;
				seen += 1;
				if (TOOL_NAME.test(String(value)) || String(value).includes('**')) {
					leaking.push(`${locale}: ${key}`);
				}
			}
		}
		expect(seen).toBeGreaterThan(0);
		expect(leaking).toEqual([]);
	});
});

describe('文の組み方', () => {
	test('the example from the issue reads as a sentence for the person', () => {
		// 英語の画面で、同じ接続に端末が 2 本あるときの断り。
		const shown = shownFailure(failureOf('consoleAmbiguous', { count: 2 }), en);

		expect(shown.text).toContain('2');
		expect(shown.text).toMatch(/console/i);
		expect(shown.detail).toBeNull();
	});

	test('puts the path into the sentence', () => {
		const failure = failureOf('noSuchPath', { path: '/srv/app/gone.conf' });

		expect(shownFailure(failure, en).text).toContain('/srv/app/gone.conf');
		expect(shownFailure(failure, ja).text).toContain('/srv/app/gone.conf');
	});

	test('says who holds the console in the screen language', () => {
		const byAi = shownFailure(failureOf('consoleHeldByAi'), en).text;
		const byPerson = shownFailure(failureOf('consoleHeldByPerson'), en).text;

		expect(byAi).toContain('AI');
		expect(byPerson).not.toBe(byAi);
	});

	test('names the file a batch stopped on', () => {
		const stopped = failureOf('permissionDenied', { item: 'b.conf', path: '/srv/app/b.conf' });

		expect(shownFailure(stopped, en).text.startsWith('b.conf')).toBe(true);
	});

	test('does not repeat the file name when the sentence already carries it', () => {
		const shown = shownFailure(failureOf('localExists', { item: 'b.conf' }), en).text;

		expect(shown.match(/b\.conf/g)).toHaveLength(1);
	});

	test('shows a size a person can read', () => {
		const shown = shownFailure(failureOf('tooLarge', { limit: 8 * 1024 * 1024 }), en).text;

		expect(shown).toContain('8.0 MB');
	});

	test('keeps what the server said as details, out of the sentence', () => {
		const shown = shownFailure(failureOf('serverFailed', { detail: 'サーバーの言い分' }), en);

		expect(shown.text).not.toContain('サーバーの言い分');
		expect(shown.detail).toBe('サーバーの言い分');
	});
});

describe('接続の管理・提案・出先の許可', () => {
	test('a refused save reads as a sentence in the screen language, not in Japanese', () => {
		// Issue #38 の例。英語の画面で、同じ識別子が 2 つあると日本語の文が出ていました。
		const shown = shownFailure(failureOf('duplicateId', { id: 'test-a' }), en);

		expect(shown.text).toContain('test-a');
		expect(shown.text).not.toMatch(/[\u3040-\u30ff\u4e00-\u9fff]/);
	});

	test('a wrong six-digit code tells the person what to type', () => {
		const shown = shownFailure(failureOf('remoteCodeMismatch'), en);

		expect(shown.text).toContain('6');
		expect(shown.detail).toBeNull();
	});

	test('keeps what the credential store said as details', () => {
		const shown = shownFailure(failureOf('secretStore', { detail: 'ストアの言い分' }), en);

		expect(shown.text).not.toContain('ストアの言い分');
		expect(shown.detail).toBe('ストアの言い分');
	});

	test('says how long a grant may last and how long the server stayed silent', () => {
		expect(shownFailure(failureOf('grantTooLong', { limit: 24 }), en).text).toContain('24');
		expect(shownFailure(failureOf('serverSilent', { count: 120 }), en).text).toContain('120');
	});

	test('names the operation that is already registered and the file a person would open', () => {
		const failure = failureOf('operationExists', { id: 'restart-app', path: '/x/operations.toml' });
		const shown = shownFailure(failure, en).text;

		expect(shown).toContain('restart-app');
		expect(shown).toContain('/x/operations.toml');
	});

	test('a failed connect carries a code, and the band uses it instead of the Japanese sentence', () => {
		// 繋ぐ口は、問い（ホスト鍵・パスフレーズ）と区別するために別の形で返します。
		// 「それ以外」の中に符丁が入っています。
		const refused = {
			kind: 'other',
			message: '認証が通りません: x',
			failure: failureOf('authFailed', { detail: 'x' })
		};
		const shown = shownFailure(refused, en);

		expect(shown.text).toBe(en('fail.authFailed'));
		expect(shown.detail).toBe('x');
	});

	test('a failed connect from an older backend still shows its sentence', () => {
		const shown = shownFailure({ kind: 'other', message: '鍵が合いません' }, en);

		expect(shown).toEqual({ text: '鍵が合いません', detail: null });
	});
});

describe('値の断りのうち、人の画面に届くもの', () => {
	test('finds the codes for a missing sudo password and a list that would stop reading', () => {
		const codes = codesInRust();

		for (const code of ['sudoPasswordNeeded', 'operationsUnparsable', 'checksUnparsable']) {
			expect(codes, code).toContain(code);
		}
	});

	test('pressing "allow from now on" without the sudo password says what to do, in the screen language', () => {
		// 英語の画面でも「うまくいきませんでした」と、詳細に日本語の文が出るだけでした。
		const shown = shownFailure(failureOf('sudoPasswordNeeded'), en);

		expect(shown.text).toMatch(/sudo password/i);
		expect(shown.text).not.toBe(en('fail.other'));
		expect(shown.text).not.toMatch(/[\u3040-\u30ff\u4e00-\u9fff]/);
		expect(shown.detail).toBeNull();
	});

	test('a list that would stop reading names the file and says nothing was written', () => {
		const why = 'TOML parse error at line 3';
		for (const [code, path] of [
			['operationsUnparsable', '/x/operations.toml'],
			['checksUnparsable', '/x/checks.toml']
		] as const) {
			const shown = shownFailure(failureOf(code, { path, detail: why }), en);

			expect(shown.text, code).toContain(path);
			expect(shown.text, code).toMatch(/nothing was (written|saved)/i);
			// 解析の言い分は長いので、文には混ぜず「詳細」に置く。
			expect(shown.text, code).not.toContain(why);
			expect(shown.detail, code).toBe(why);
		}
	});

	test('every language has its own sentence for these three', () => {
		for (const code of ['sudoPasswordNeeded', 'operationsUnparsable', 'checksUnparsable']) {
			const sentences = LOCALES.map(
				(locale) => shownFailure(failureOf(code), translator(locale.code)).text
			);

			expect(new Set(sentences).size, code).toBe(LOCALES.length);
		}
	});
});

describe('符丁の無い失敗', () => {
	test('an unmapped reason falls back to a plain sentence and keeps the raw text as details', () => {
		const raw = '**呼び直して確かめないでください** —— `await_answer` で待ってください';
		const shown = shownFailure(failureOf('other', { detail: raw }), en);

		expect(shown.text).toBe(en('fail.other'));
		expect(shown.text).not.toContain('**');
		expect(shown.detail).toBe(raw);
	});

	test('a code this screen does not know yet falls back the same way and names the code', () => {
		const shown = shownFailure(failureOf('somethingNewer', { detail: 'x' }), en);

		expect(shown.text).toBe(en('fail.other'));
		expect(shown.detail).toContain('somethingNewer');
		expect(shown.detail).toContain('x');

		expect(shownFailure(failureOf('somethingNewer'), ja).detail).toBe('somethingNewer');
	});

	test('a plain string is shown as it is, never as [object Object]', () => {
		expect(shownFailure('Timed out', en)).toEqual({ text: 'Timed out', detail: null });
		expect(shownFailure(new Error('boom'), en)).toEqual({ text: 'boom', detail: null });
		expect(shownFailure({ unexpected: true }, en).text).not.toContain('[object Object]');
	});

	test('tells a structured failure from anything else', () => {
		expect(isScreenFailure({ code: 'noSuchPath' })).toBe(true);
		expect(isScreenFailure('noSuchPath')).toBe(false);
		expect(isScreenFailure(null)).toBe(false);
		expect(isScreenFailure({ kind: 'other', message: 'x' })).toBe(false);
	});
});
