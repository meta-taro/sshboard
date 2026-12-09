// @vitest-environment jsdom
/**
 * **面の呼び名も、選んだ言語で読み上げる。**
 *
 * 接続を登録する面の呼び名（`aria-label`）だけが日本語のまま直書きされていて、
 * 英語で使っている人の読み上げに、日本語が 1 つ混ざっていました。
 */
import { cleanup, render } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...a: unknown[]) => invoke(...a) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => () => {} }));

import { i18n } from '$lib/i18n/i18n.svelte';
import { CATALOGS, FALLBACK } from '$lib/i18n/messages';

import ConnectionManager from './ConnectionManager.svelte';

let before = '';

beforeEach(() => {
	before = i18n.locale;
	invoke.mockReset();
	invoke.mockImplementation((cmd: string) => {
		if (cmd === 'connections_list') return Promise.resolve([]);
		if (cmd === 'connections_path') return Promise.resolve('/tmp/connections.toml');
		return Promise.resolve(undefined);
	});
});

afterEach(() => {
	cleanup();
	i18n.locale = before;
});

for (const locale of ['en', 'ja', 'de']) {
	test(`names the connection manager in the chosen language (${locale})`, () => {
		// Arrange
		i18n.locale = locale;
		const expected = (CATALOGS[locale] as Record<string, string>)['conn.manager'];
		expect(expected ?? FALLBACK['conn.manager' as keyof typeof FALLBACK]).toBeTruthy();

		// Act
		const { container } = render(ConnectionManager);

		// Assert
		expect(container.querySelector('section.manager')?.getAttribute('aria-label')).toBe(expected);
	});
}
