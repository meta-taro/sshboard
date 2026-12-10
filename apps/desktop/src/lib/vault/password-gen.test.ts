/**
 * **パスワードを作る釦。**
 *
 * 乱数は OS のもの（`crypto.getRandomValues`）。**`Math.random` は使いません** ——
 * 当てられる乱数で作ったパスワードは、長くても弱い。
 */
import { describe, expect, test } from 'vitest';

import { GENERATED_LENGTH, generatePassword, type Fill } from './password-gen';

describe('パスワードを作る', () => {
	test('makes twenty characters by default', () => {
		expect(generatePassword()).toHaveLength(GENERATED_LENGTH);
		expect(GENERATED_LENGTH).toBe(20);
	});

	test('always carries a lower-case letter, an upper-case letter, a digit and a symbol', () => {
		for (let n = 0; n < 50; n += 1) {
			const made = generatePassword();
			expect(made, made).toMatch(/[a-z]/);
			expect(made, made).toMatch(/[A-Z]/);
			expect(made, made).toMatch(/[0-9]/);
			expect(made, made).toMatch(/[^a-zA-Z0-9]/);
		}
	});

	test('does not repeat itself', () => {
		const made = new Set(Array.from({ length: 20 }, () => generatePassword()));
		expect(made.size).toBe(20);
	});

	test('leaves out the characters people misread', () => {
		for (let n = 0; n < 50; n += 1) {
			expect(generatePassword()).not.toMatch(/[0O1lI|]/);
		}
	});

	test('takes its randomness from the source it is given', () => {
		let asked = 0;
		const counting: Fill = (into) => {
			asked += 1;
			crypto.getRandomValues(into);
		};

		generatePassword(GENERATED_LENGTH, counting);

		expect(asked).toBeGreaterThan(0);
	});

	test('throws away numbers that would favour some characters', () => {
		// 2^32 は字の数で割り切れないので、端の数をそのまま使うと前の方の字が出やすくなる。
		// **端の数は捨てて、引き直す。**
		let call = 0;
		const edgeFirst: Fill = (into) => {
			call += 1;
			if (call === 1) into.fill(0xffffffff);
			else crypto.getRandomValues(into);
		};

		const made = generatePassword(GENERATED_LENGTH, edgeFirst);

		expect(made).toHaveLength(GENERATED_LENGTH);
		expect(call).toBeGreaterThan(1);
	});
});
