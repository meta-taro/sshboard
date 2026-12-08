import { describe, expect, test } from 'vitest';

import { isFileMode } from './file-mode';

/** **権限は 8 進数 3〜4 桁だけ**（Rust 側の `parse_mode` と同じ線）。 */
describe('isFileMode', () => {
	test('accepts three or four octal digits', () => {
		expect(isFileMode('644')).toBe(true);
		expect(isFileMode(' 0750 ')).toBe(true);
	});

	test('refuses symbolic forms, non-octal digits and wrong lengths', () => {
		for (const bad of ['', 'u+x', '888', '64', '07777', '0o644']) {
			expect(isFileMode(bad), bad).toBe(false);
		}
	});
});
