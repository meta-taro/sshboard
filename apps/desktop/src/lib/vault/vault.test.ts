/**
 * **パスワード管理の、画面の側の決まりごと。**
 *
 * - 実行体は断った理由を**符丁**で返します。文は画面で組むので、
 *   **符丁を足したのに文を足し忘れる**と、画面に鍵がそのまま出ます。ここで見張ります。
 * - 探すのは題・ユーザー名・URL。**パスワードは画面に無いので、探せません。**
 */
import { describe, expect, test } from 'vitest';

import { FALLBACK, type MessageKey } from '$lib/i18n/messages';

import failureSource from '../../../src-tauri/src/vault_cmd/failure.rs?raw';
import {
	failureText,
	idleMs,
	isBiometricOnly,
	isLockedFailure,
	matching,
	type LoginEntry,
	type VaultFailure,
	type VaultStatus
} from './vault';

/** 鍵と差し込みをそのまま返す、試験用の訳し手。 */
const t = (key: MessageKey, vars?: Record<string, string | number>) =>
	vars ? `${key} ${JSON.stringify(vars)}` : key;

function failure(over: Partial<VaultFailure>): VaultFailure {
	return { code: 'locked', attemptsLeft: null, secsLeft: null, limit: null, factor: null, detail: null, ...over };
}

const STATUS: VaultStatus = {
	unlocked: true,
	biometric: false,
	masterPassword: false,
	totp: false,
	hasFactor: true,
	masterPasswordStored: false,
	relockAfterSecs: 300
};

describe('断った理由を文にする', () => {
	test('every code the app can send has a sentence', () => {
		// **実行体のソースから符丁を拾う。**手で並べると、足し忘れた日に素通りします。
		const codes = [...failureSource.matchAll(/Self::(?:of|with_detail)\(\s*"([a-zA-Z]+)"/g)].map(
			(found) => found[1]
		);
		expect(codes.length, '符丁を 1 つも拾えていない（拾い方が古い）').toBeGreaterThan(20);
		const missing = codes.filter((code) => !(`vault.error.${code}` in FALLBACK));
		expect(missing, `文が無い符丁: ${missing.join(', ')}`).toEqual([]);
	});

	test('passes the numbers into the sentence', () => {
		expect(failureText(failure({ code: 'wrongMasterPassword', attemptsLeft: 3 }), t)).toContain(
			'"left":3'
		);
		expect(failureText(failure({ code: 'lockedOut', secsLeft: 120 }), t)).toContain('"secs":120');
		expect(failureText(failure({ code: 'tooLarge', limit: 1200 }), t)).toContain('"limit":1200');
	});

	test('names the factor in the language on screen', () => {
		const text = failureText(failure({ code: 'factorNotReady', factor: 'totp' }), t);

		expect(text).toContain('vault.error.factorNotReady');
		expect(text).toContain('"factor":"vault.factor.totp"');
	});

	test('keeps what the system said', () => {
		const text = failureText(failure({ code: 'biometricRefused', detail: 'cancelled' }), t);

		expect(text).toContain('"detail":"cancelled"');
	});

	test('does not print a bare key for a code it does not know', () => {
		const text = failureText(failure({ code: 'somethingNew' }), t);

		expect(text).toContain('vault.error.internal');
		expect(text).toContain('somethingNew');
	});

	test('shows anything else as it came', () => {
		expect(failureText('plain text', t)).toBe('plain text');
		expect(failureText(new Error('boom'), t)).toContain('boom');
	});
});

describe('閉じたことに気づく', () => {
	test('treats locked and not-set-up as “go back to the door”', () => {
		expect(isLockedFailure(failure({ code: 'locked' }))).toBe(true);
		expect(isLockedFailure(failure({ code: 'noFactor' }))).toBe(true);
		expect(isLockedFailure(failure({ code: 'wrongCode' }))).toBe(false);
		expect(isLockedFailure('locked')).toBe(false);
	});
});

describe('探す', () => {
	const ENTRIES: LoginEntry[] = [
		{ id: 'b', title: 'Shop', username: 'demo-user', url: 'https://shop.example.invalid', note: '' },
		{ id: 'a', title: 'bank', username: 'someone', url: 'https://bank.example.invalid', note: 'card' },
		{ id: 'c', title: 'Mail', username: 'demo-user', url: '', note: '' }
	];

	test('lists everything by title when nothing is typed', () => {
		expect(matching(ENTRIES, '  ').map((entry) => entry.title)).toEqual(['bank', 'Mail', 'Shop']);
	});

	test('finds by title, username or URL, ignoring case', () => {
		expect(matching(ENTRIES, 'SHOP').map((entry) => entry.id)).toEqual(['b']);
		expect(matching(ENTRIES, 'demo-user').map((entry) => entry.id)).toEqual(['c', 'b']);
		expect(matching(ENTRIES, 'bank.example').map((entry) => entry.id)).toEqual(['a']);
		expect(matching(ENTRIES, 'nothing-like-this')).toEqual([]);
	});

	test('leaves the list it was given untouched', () => {
		const before = ENTRIES.map((entry) => entry.id);
		matching(ENTRIES, '');
		expect(ENTRIES.map((entry) => entry.id)).toEqual(before);
	});
});

describe('生体認証だけ', () => {
	test('is true only when nothing else is asked for', () => {
		expect(isBiometricOnly({ ...STATUS, biometric: true })).toBe(true);
		expect(isBiometricOnly({ ...STATUS, biometric: true, masterPassword: true })).toBe(false);
		expect(isBiometricOnly({ ...STATUS, biometric: true, totp: true })).toBe(false);
		expect(isBiometricOnly({ ...STATUS, masterPassword: true })).toBe(false);
	});
});

describe('使わないときに閉じるまで', () => {
	test('follows the setting, five minutes by default', () => {
		expect(idleMs(STATUS)).toBe(5 * 60_000);
		expect(idleMs({ ...STATUS, relockAfterSecs: 120 })).toBe(120_000);
	});

	test('uses the short window when the setting is “ask every time”', () => {
		expect(idleMs({ ...STATUS, relockAfterSecs: 0 })).toBe(60_000);
	});
});
