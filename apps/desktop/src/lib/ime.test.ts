// @vitest-environment jsdom
import { expect, test } from 'vitest';

import { isComposingKey } from './ime';

test('an Enter that confirms a conversion is not a plain Enter', () => {
	expect(isComposingKey(new KeyboardEvent('keydown', { key: 'Enter', isComposing: true }))).toBe(true);
});

test('WebKit reports the confirming Enter with keyCode 229 only', () => {
	expect(isComposingKey(new KeyboardEvent('keydown', { key: 'Enter', keyCode: 229 }))).toBe(true);
});

test('a plain Enter goes through', () => {
	expect(isComposingKey(new KeyboardEvent('keydown', { key: 'Enter', keyCode: 13 }))).toBe(false);
});
